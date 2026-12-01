//! Helpers to read hostile JSON parameters.

use serde_json::Value;
use solidcore_record::{Vec2, Vec3};
use solidcraft_doc::Expr;

use crate::{EngineError, Result, kernel};

pub fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.to_string(), msg: msg.into() }
}

/// Resolve a reference only when one item matches. Callers retain their own name/id precedence;
/// a repeated name reports every matching id instead of choosing an arbitrary item.
pub(crate) fn unique_reference<T>(cmd: &str, kind: &str, key: &str, mut matches: impl Iterator<Item = (u64, T)>) -> Result<Option<T>> {
    let Some((first_id, first)) = matches.next() else { return Ok(None) };
    if let Some((second_id, _)) = matches.next() {
        let mut ids = vec![first_id, second_id];
        ids.extend(matches.map(|(id, _)| id));
        ids.sort_unstable();
        let ids = ids.iter().map(u64::to_string).collect::<Vec<_>>().join(", ");
        return Err(bad(cmd, format!("ambiguous {kind} `{key}`; matching IDs: {ids}; use a numeric {kind} ID")));
    }
    Ok(Some(first))
}

/// The size (1e9) from which a number is out of range for any parameter: no length, angle or
/// count a design holds comes near it, and past it arithmetic loses the mm.
pub const MAX_MAGNITUDE: f64 = 1e9;

pub fn finite(x: f64) -> Option<f64> {
    (x.is_finite() && x.abs() < MAX_MAGNITUDE).then_some(x)
}

pub fn str_<'a>(p: &'a Value, k: &str) -> Option<&'a str> {
    p.get(k).and_then(Value::as_str)
}

pub fn bool_(p: &Value, k: &str) -> Option<bool> {
    p.get(k).and_then(Value::as_bool)
}

// Three kinds of value are written as two or three numbers in brackets, and each has its own
// reader so that each can follow its own rules (#23215):
// - a place: where something is, in mm ([`vec2`], [`vec3`], [`req_vec2`], [`req_vec3`]);
// - a move: how far something goes along each axis, in mm ([`move2`], [`move3`], [`req_move2`]);
// - a direction: which way something points, with no unit ([`direction2`], [`direction3`]).
// All three read numbers the same way today. Whether a direction may be zero, and whether it is
// normalized, is still the caller's check.

/// A place in mm: `[x, y]` or `{x, y}` of finite numbers.
pub fn vec2(v: &Value) -> Option<Vec2> {
    match v {
        Value::Array(a) if a.len() == 2 => Some(Vec2::new(finite(a.first()?.as_f64()?)?, finite(a.get(1)?.as_f64()?)?)),
        Value::Object(o) => Some(Vec2::new(finite(o.get("x")?.as_f64()?)?, finite(o.get("y")?.as_f64()?)?)),
        _ => None,
    }
}

/// A place in mm: `[x, y, z]` or `{x, y, z}` of finite numbers.
pub fn vec3(v: &Value) -> Option<Vec3> {
    match v {
        Value::Array(a) if a.len() == 3 => Some(Vec3::new(finite(a.first()?.as_f64()?)?, finite(a.get(1)?.as_f64()?)?, finite(a.get(2)?.as_f64()?)?)),
        Value::Object(o) => Some(Vec3::new(finite(o.get("x")?.as_f64()?)?, finite(o.get("y")?.as_f64()?)?, finite(o.get("z")?.as_f64()?)?)),
        _ => None,
    }
}

/// Whether `v` has the shape of a point of `n` coordinates whose numbers are not all usable (a
/// coordinate of 1e9 or more in size): a point given that cannot be used, never one left out.
fn unusable_point(v: &Value, n: usize) -> bool {
    let out_of_range = |c: &Value| c.as_f64().is_some() && c.as_f64().and_then(finite).is_none();
    match v {
        Value::Array(a) if a.len() == n => a.iter().all(Value::is_number) && a.iter().any(out_of_range),
        Value::Object(o) => {
            let cs: Vec<Option<&Value>> = ["x", "y", "z"].iter().take(n).map(|c| o.get(*c)).collect();
            cs.iter().all(|c| c.is_some_and(Value::is_number)) && cs.iter().flatten().any(|c| out_of_range(c))
        }
        _ => false,
    }
}

/// The words that refuse the point `k`, given with a coordinate out of range.
pub(crate) fn point_out_of_range_words(k: &str) -> String {
    format!("`{k}` must be a point with coordinates between -1e9 and 1e9 (a coordinate is out of range)")
}

fn point_out_of_range(cmd: &str, k: &str) -> EngineError {
    bad(cmd, point_out_of_range_words(k))
}

/// Why a value given for a point `[x, y]` or `[x, y, z]` cannot be used.
enum PointFault {
    /// Not a list or object of the right length, or a coordinate that is no number.
    Shape,
    /// A number of 1e9 or more in size.
    OutOfRange,
}

/// The `n` coordinates (2 or 3) of the point `v`: a list of `n` numbers or an object with `x`,
/// `y` (and `z`), every one a finite number of less than 1e9 in size. A text, a non-finite
/// number or a list of another length is a fault, never a point at the origin.
fn point_coords(v: &Value, n: usize) -> std::result::Result<[f64; 3], PointFault> {
    let raw: Vec<&Value> = match v {
        Value::Array(a) if a.len() == n => a.iter().collect(),
        Value::Object(o) => ["x", "y", "z"].iter().take(n).map(|c| o.get(*c)).collect::<Option<Vec<_>>>().ok_or(PointFault::Shape)?,
        _ => return Err(PointFault::Shape),
    };
    let mut out = [0.0; 3];
    let mut range = false;
    for (slot, c) in out.iter_mut().zip(raw) {
        let x = c.as_f64().ok_or(PointFault::Shape)?;
        if !x.is_finite() {
            return Err(PointFault::Shape);
        }
        range |= x.abs() >= MAX_MAGNITUDE;
        *slot = x;
    }
    if range { Err(PointFault::OutOfRange) } else { Ok(out) }
}

fn point_fault(cmd: &str, k: &str, n: usize, fault: PointFault) -> EngineError {
    match fault {
        PointFault::OutOfRange => bad(cmd, point_out_of_range_words(k)),
        PointFault::Shape if n == 2 => bad(cmd, format!("`{k}` must be a point [x, y] of numbers between -1e9 and 1e9")),
        PointFault::Shape => bad(cmd, format!("`{k}` must be a point [x, y, z] of numbers between -1e9 and 1e9")),
    }
}

/// An optional point `[x, y]` (or `{x, y}`): `Ok(None)` when the key is missing or `null`, the
/// point when it is one, and an error naming the key and the command for anything else (a text
/// coordinate, a non-finite or out-of-range number, a list of another length, a value of
/// another kind). A point that was given and cannot be used is never read as left out, which
/// would put it at the origin or leave it to a default.
pub fn opt_vec2(cmd: &str, p: &Value, k: &str) -> Result<Option<Vec2>> {
    match p.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => point_coords(v, 2).map(|c| Some(Vec2::new(c[0], c[1]))).map_err(|f| point_fault(cmd, k, 2, f)),
    }
}

/// An optional point `[x, y, z]`, as [`opt_vec2`].
pub fn opt_vec3(cmd: &str, p: &Value, k: &str) -> Result<Option<Vec3>> {
    match p.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => point_coords(v, 3).map(|c| Some(Vec3::new(c[0], c[1], c[2]))).map_err(|f| point_fault(cmd, k, 3, f)),
    }
}

/// An optional point for a key that is also read another way (a name, an expression per
/// coordinate, a reference): a value that is not a plain list or object of numbers reads as no
/// point here, for the caller's other reading, and a plain list or object of numbers with one out
/// of range (1e9 or more in size) is refused naming the key. Use [`opt_vec3`] for a key that
/// takes a point and nothing else.
pub fn opt_vec3_or_other(cmd: &str, p: &Value, k: &str) -> Result<Option<Vec3>> {
    match p.get(k) {
        Some(v) if unusable_point(v, 3) => Err(bad(cmd, point_out_of_range_words(k))),
        v => Ok(v.and_then(vec3)),
    }
}

/// [`opt_vec3_or_other`] for a point `[x, y]`.
pub fn opt_vec2_or_other(cmd: &str, p: &Value, k: &str) -> Result<Option<Vec2>> {
    match p.get(k) {
        Some(v) if unusable_point(v, 2) => Err(bad(cmd, point_out_of_range_words(k))),
        v => Ok(v.and_then(vec2)),
    }
}

/// Whether `v` is a point (two or three coordinates) given with a coordinate out of range: a
/// value given that cannot be used, never one left out.
pub fn point_out_of_range_value(v: &Value) -> bool {
    unusable_point(v, 2) || unusable_point(v, 3)
}

/// The refusal of the point `k` of `p` when it is given with a coordinate out of range, for a
/// handler that reads the point later through a reader that gives `None` for it. `Ok(())` for
/// every other value, including one that is no point.
pub fn refuse_point_out_of_range(cmd: &str, p: &Value, k: &str) -> Result<()> {
    match p.get(k) {
        Some(v) if point_out_of_range_value(v) => Err(point_out_of_range(cmd, k)),
        _ => Ok(()),
    }
}

/// The first of the points `keys` of `p` given out of range, refused (see
/// [`refuse_point_out_of_range`]).
pub fn refuse_points_out_of_range(cmd: &str, p: &Value, keys: &[&str]) -> Result<()> {
    keys.iter().try_for_each(|k| refuse_point_out_of_range(cmd, p, k))
}

pub fn req_vec2(cmd: &str, p: &Value, k: &str) -> Result<Vec2> {
    opt_vec2_or_other(cmd, p, k)?.ok_or_else(|| bad(cmd, format!("`{k}` must be a point [x, y]")))
}

pub fn req_vec3(cmd: &str, p: &Value, k: &str) -> Result<Vec3> {
    opt_vec3_or_other(cmd, p, k)?.ok_or_else(|| bad(cmd, format!("`{k}` must be a point [x, y, z]")))
}

/// A move in mm: `[dx, dy]` or `{x, y}` of finite numbers, how far along each sketch axis.
pub fn move2(v: &Value) -> Option<Vec2> {
    vec2(v)
}

/// A move in mm: `[dx, dy, dz]` or `{x, y, z}` of finite numbers, how far along each axis.
pub fn move3(v: &Value) -> Option<Vec3> {
    vec3(v)
}

/// A required move in mm, as [`move2`] reads it.
pub fn req_move2(cmd: &str, p: &Value, k: &str) -> Result<Vec2> {
    p.get(k).and_then(move2).ok_or_else(|| bad(cmd, format!("`{k}` must be a move [x, y]")))
}

/// A direction in a sketch: `[x, y]` or `{x, y}` of finite numbers. Only which way it points
/// counts, so it has no unit. It may be zero: the caller decides whether that is allowed.
pub fn direction2(v: &Value) -> Option<Vec2> {
    vec2(v)
}

/// A direction: `[x, y, z]` or `{x, y, z}` of finite numbers. Only which way it points counts,
/// so it has no unit. It may be zero: the caller decides whether that is allowed.
pub fn direction3(v: &Value) -> Option<Vec3> {
    vec3(v)
}

pub fn vec2_list(cmd: &str, p: &Value, k: &str, max: usize) -> Result<Vec<Vec2>> {
    let a = p.get(k).and_then(Value::as_array).ok_or_else(|| bad(cmd, format!("`{k}` must be a list of points")))?;
    if a.len() > max {
        return Err(bad(cmd, format!("`{k}` has too many points")));
    }
    a.iter().map(|v| vec2(v).ok_or_else(|| bad(cmd, format!("`{k}` must contain [x, y] points")))).collect()
}

/// A finite number given for an expression, as the expression's text (`8` → `"8"`, which reads
/// as mm or degrees by context).
pub fn number_text(n: &serde_json::Number) -> Option<String> {
    n.as_f64().and_then(finite).map(|v| format!("{v}"))
}

/// The longest expression text a parameter may carry, in bytes (`str::len`; a two-byte letter
/// counts twice): far longer than any real formula, short enough that a hostile value cannot
/// make the evaluator chew on megabytes. The refusals say bytes, as this counts.
const MAX_EXPR_TEXT: usize = 4096;

/// How a value given for a number reads. Every number parameter of every command is read
/// through this one classification ([`opt_expr`], [`req_expr`], [`opt_num`], [`req_num`]), so
/// a value that was given is never taken for one that was left out:
///
/// - `Absent`: the key is missing or `null`.
/// - `Lenient`: a value of a kind that is no number at all (a flag, a blank text, a list or an
///   object). An optional parameter reads it as not given, as it always has; the parameter
///   check reports it in `Warn` and refuses it in `Strict`. A required parameter refuses it.
/// - `Number`: a finite number of less than 1e9 in size.
/// - `Text`: a text that is not blank, read as an expression (it is evaluated, and refused if
///   it does not evaluate, by the command).
/// - `Unusable`: a number of 1e9 or more in size, or a text too long to be an expression. This
///   is a value that was given and cannot be used, so every reader refuses it, in every
///   parameter-check level, naming the parameter.
enum Given<'a> {
    Absent,
    Lenient,
    Number(f64),
    Text(&'a str),
    Unusable(&'static str),
}

fn given(v: Option<&Value>) -> Given<'_> {
    match v {
        None | Some(Value::Null) => Given::Absent,
        Some(Value::Number(n)) => match n.as_f64().and_then(finite) {
            Some(x) => Given::Number(x),
            None => Given::Unusable("must be a number between -1e9 and 1e9"),
        },
        Some(Value::String(s)) if s.trim().is_empty() => Given::Lenient,
        Some(Value::String(s)) if s.len() > MAX_EXPR_TEXT => Given::Unusable("must be an expression of at most 4096 bytes"),
        Some(Value::String(s)) => Given::Text(s.trim()),
        Some(Value::Bool(_) | Value::Array(_) | Value::Object(_)) => Given::Lenient,
    }
}

/// An expression parameter: a number (mm or degrees by context) or an expression string.
pub fn expr(p: &Value, k: &str) -> Option<Expr> {
    match p.get(k)? {
        Value::Number(n) => number_text(n).map(Expr::new),
        Value::String(s) if !s.trim().is_empty() && s.len() <= 4096 => Some(Expr::new(s.trim())),
        _ => None,
    }
}

/// Why `v` isn't an expression parameter, for the message: a number out of range or a text too
/// long says so, rather than that it isn't a number or an expression at all.
pub fn expr_problem(v: Option<&Value>) -> &'static str {
    match given(v) {
        Given::Unusable(why) => why,
        _ => "must be a number or an expression",
    }
}

/// The refusal of a value that is given and cannot be used. An optional parameter says what was
/// given, as it is not the absence of a value; a required one keeps the words of its schema
/// contract, which strict checking refuses with.
fn unusable(cmd: &str, k: &str, why: &str, v: Option<&Value>, optional: bool) -> EngineError {
    match v {
        Some(Value::Number(n)) if optional => bad(cmd, format!("`{k}` {why} ({n} is out of range)")),
        Some(Value::String(s)) if optional && s.len() > MAX_EXPR_TEXT => bad(cmd, format!("`{k}` {why} (a text of {} bytes was given)", s.len())),
        Some(Value::Number(_)) => bad(cmd, format!("`{k}` {why}")),
        Some(Value::String(s)) if s.len() > MAX_EXPR_TEXT => bad(cmd, format!("`{k}` {why}")),
        Some(v) => bad(cmd, format!("`{k}` {why}, not {}", json_brief(v))),
        None => bad(cmd, format!("`{k}` {why}")),
    }
}

/// An optional expression parameter: `Ok(None)` when the key is absent or `null` (or holds a
/// value of no number's kind, see [`Given`]), `Ok(Some(_))` for a number or a text, and an error
/// naming the parameter when the value is given but cannot be used (a number of 1e9 or more in
/// size, a text over 4096 bytes). Such a value is never read as left out, so a caller that
/// then defaults (a 1e9 degree revolve as a full turn, a 1e9 mm offset as no offset) cannot take
/// a value the caller gave for one it left out.
pub fn opt_expr(cmd: &str, p: &Value, k: &str) -> Result<Option<Expr>> {
    match given(p.get(k)) {
        Given::Absent | Given::Lenient => Ok(None),
        Given::Number(x) => Ok(Some(Expr::new(format!("{x}")))),
        Given::Text(s) => Ok(Some(Expr::new(s))),
        Given::Unusable(why) => Err(unusable(cmd, k, why, p.get(k), true)),
    }
}

/// A required expression parameter: as [`opt_expr`], with a missing or lenient value refused.
pub fn req_expr(cmd: &str, p: &Value, k: &str) -> Result<Expr> {
    match given(p.get(k)) {
        Given::Number(x) => Ok(Expr::new(format!("{x}"))),
        Given::Text(s) => Ok(Expr::new(s)),
        Given::Unusable(why) => Err(unusable(cmd, k, why, p.get(k), false)),
        Given::Absent | Given::Lenient => Err(bad(cmd, format!("`{k}` {}", expr_problem(p.get(k))))),
    }
}

/// The expression of an element `v` of a list parameter `k` (a list of expressions), refused in
/// words when it is not one.
pub fn expr_item(cmd: &str, k: &str, v: &Value) -> Result<Expr> {
    match given(Some(v)) {
        Given::Number(x) => Ok(Expr::new(format!("{x}"))),
        Given::Text(s) => Ok(Expr::new(s)),
        Given::Unusable(why) => Err(unusable(cmd, k, why, Some(v), false)),
        Given::Absent | Given::Lenient => Err(bad(cmd, format!("`{k}` must hold numbers or expressions, not {}", json_brief(v)))),
    }
}

/// An optional plain-number parameter (no expression): `Ok(None)` when absent or `null`,
/// `Ok(Some(x))` for a finite number of less than 1e9 in size, and an error naming the parameter
/// for a number out of that range, which is given and cannot be used.
///
/// A text is no expression here, and not a number either, even one that spells a number: `"5"` is
/// refused as `"abc"` is, because reading it as left out would give the parameter its default
/// (`"2"` for a scale inserted at 1). A text that
/// reads as a number out of range (`"1e10"`) is the number out of range, refused as the number
/// is, and any other text (`"1e9*2"`, `"NaN"`, one over 4096 bytes) is refused naming the
/// parameter: it was given and cannot be used, so it is never read as left out, which would
/// default it. A flag, a blank text, a list or an object is a value of the wrong kind (see
/// [`Given`]): read as not given, reported by the parameter check in `Warn` and refused in
/// `Strict`.
pub fn opt_num(cmd: &str, p: &Value, k: &str) -> Result<Option<f64>> {
    plain_number(cmd, p, k, true)
}

fn plain_number(cmd: &str, p: &Value, k: &str, optional: bool) -> Result<Option<f64>> {
    match (given(p.get(k)), p.get(k)) {
        (Given::Number(x), _) => Ok(Some(x)),
        (Given::Unusable(why), Some(v)) => Err(unusable(cmd, k, why, Some(v), optional)),
        // A text that reads as a number out of range is that number, refused as the number is.
        (Given::Text(s), _) if text_out_of_range(s) => {
            let why = "must be a number between -1e9 and 1e9";
            Err(if optional { bad(cmd, format!("`{k}` {why} ({s} is out of range)")) } else { bad(cmd, format!("`{k}` {why}")) })
        }
        // Any other text was given and is no number to an optional parameter, whatever it spells
        // (`"2"` for a scale read as left out was a scale of 1): refused naming the parameter, not
        // read as left out. A required number refuses a text too, in its contract's words.
        (Given::Text(s), _) if optional => {
            Err(text_number_problem(cmd, k, s, false).unwrap_or_else(|| bad(cmd, format!("`{k}` must be a number, not a text"))))
        }
        _ => Ok(None),
    }
}

/// A list or an object given for the number `k` was given and cannot be used: refused naming the
/// key, never read as left out (which would default it). A key left out or `null` is fine. A flag
/// stays read as left out, which designs and tests that pin it rely on.
pub fn refuse_list_or_object(cmd: &str, p: &Value, k: &str) -> Result<()> {
    match p.get(k) {
        Some(v @ (Value::Array(_) | Value::Object(_))) => Err(bad(cmd, format!("`{k}` must be a number, not {}", json_brief(v)))),
        _ => Ok(()),
    }
}

/// The value of `k` is a text that reads as an expression (it holds a digit, is within the size
/// limits and is not a number out of range): valid input for a tolerance or radius, as it is on
/// main, so it is never refused here. The Strict check refuses a text for a number by itself.
fn is_expression_text(p: &Value, k: &str) -> bool {
    matches!(given(p.get(k)), Given::Text(s) if !text_out_of_range(s) && s.bytes().any(|b| b.is_ascii_digit()))
}

/// An optional number that must be greater than 0 (a tolerance, a radius): `Ok(None)` when left
/// out, the number when it is positive, and a refusal naming the command and the key for a
/// number of 0 or less, which was given and cannot be used, so it is never replaced by the
/// default.
pub fn opt_positive(cmd: &str, p: &Value, k: &str) -> Result<Option<f64>> {
    refuse_list_or_object(cmd, p, k)?;
    if is_expression_text(p, k) {
        return Ok(None);
    }
    match opt_num(cmd, p, k)? {
        Some(x) if x <= 0.0 => Err(bad(cmd, format!("`{k}` must be greater than 0 ({x} was given)"))),
        other => Ok(other),
    }
}

/// An optional number that must be 0 or more (a distance 0 leaves off).
pub fn opt_non_negative(cmd: &str, p: &Value, k: &str) -> Result<Option<f64>> {
    refuse_list_or_object(cmd, p, k)?;
    if is_expression_text(p, k) {
        return Ok(None);
    }
    match opt_num(cmd, p, k)? {
        Some(x) if x < 0.0 => Err(bad(cmd, format!("`{k}` must be 0 or more ({x} was given)"))),
        other => Ok(other),
    }
}

/// Why `v` is not a joint value, in words. A number out of range names its `key`; a value of
/// another kind (null, a boolean, a list) keeps the contract's words, "a joint value must be ...",
/// which the schema tests pin.
pub fn joint_value_words(key: Option<&str>, v: &Value) -> String {
    let why = expr_problem(Some(v));
    match (key, v) {
        (Some(k), Value::Number(_)) => format!("`{k}` {why}"),
        _ => format!("a joint value {why}"),
    }
}

/// The refusal of a text that spells no usable number: `NaN` is not a number, `inf` and a number
/// of 1e9 or more in size are out of range. `None` for any other text (an expression, a name),
/// and for a text that names a parameter (`is_parameter`), which is the parameter, not a number.
pub fn text_number_problem(cmd: &str, k: &str, text: &str, is_parameter: bool) -> Option<EngineError> {
    let t = text.trim();
    if is_parameter || t.bytes().any(|b| b.is_ascii_digit()) && !text_out_of_range(t) {
        return None;
    }
    if text_out_of_range(t) {
        return Some(bad(cmd, format!("`{k}` must be a number between -1e9 and 1e9 ({t} is out of range)")));
    }
    let word = t.trim_start_matches(['+', '-']).to_ascii_lowercase();
    match word.as_str() {
        "nan" => Some(bad(cmd, format!("`{k}` must be a number: {t} is not a number"))),
        "inf" | "infinity" => Some(bad(cmd, format!("`{k}` must be a number between -1e9 and 1e9 ({t} is out of range)"))),
        _ => None,
    }
}

/// `s` is the text of a number of 1e9 or more in size (`1e10`, `1e400`). `NaN` and `inf` have no
/// digits: they stay texts like any other.
pub(crate) fn text_out_of_range(s: &str) -> bool {
    s.bytes().any(|b| b.is_ascii_digit()) && s.parse::<f64>().is_ok_and(|x| !x.is_nan() && x.abs() >= MAX_MAGNITUDE)
}

/// A required plain-number parameter: as [`opt_num`], with anything but a usable number refused.
pub fn req_num(cmd: &str, p: &Value, k: &str) -> Result<f64> {
    plain_number(cmd, p, k, false)?.ok_or_else(|| bad(cmd, format!("`{k}` must be a number")))
}

/// [`opt_num`] for a site whose contract words its own refusal: a text that is no number is
/// refused in `wording`, which names the key. A number or text out of range keeps the words every
/// site gives it.
pub fn opt_num_or(cmd: &str, p: &Value, k: &str, wording: &str) -> Result<Option<f64>> {
    opt_num(cmd, p, k).map_err(|e| {
        let out_of_range = p.get(k).is_some_and(|v| v.is_number() || v.as_str().is_some_and(text_out_of_range));
        if out_of_range { e } else { bad(cmd, wording) }
    })
}

/// The most names a list parameter may carry.
pub(crate) const MAX_STRING_LIST: usize = 10_000;

/// The command name for a caller that does not know it: the engine names the command that ran
/// when the error reaches it.
pub const UNKNOWN_COMMAND: &str = "";

/// A short description of a value that is not a name, for the message that refuses it. The
/// schema contracts quote it too (`schema::config::NameList`), so strict refuses with the same
/// words.
pub(crate) fn json_brief(v: &Value) -> String {
    match v {
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => format!("\"{s}\""),
        // A list or an object is named by its kind alone: it can be long.
        Value::Array(_) => "a list".to_string(),
        Value::Object(_) => "an object".to_string(),
    }
}

/// A list of names given as a parameter: a list of names, or a single name as a string.
///
/// A value of any other kind is refused instead of read as an empty list: an empty list means
/// "every body" to most commands, so a wrong type would act on the whole model (#6651). An
/// entry that is not a name is refused too, and a list longer than [`MAX_STRING_LIST`] names is
/// refused rather than cut short.
///
/// A missing parameter is an empty list (it was not given), and so is `null`: the schema
/// contract declares these parameters optional and reads `null` as absent, as it does for
/// `str_`. A plain string is a list of one (the shorthand the repository allows on purpose).
///
/// The command's name is in the message. A caller that does not know it passes an empty
/// string: the engine names the command that ran when the error reaches it.
pub fn string_list(cmd: &str, p: &Value, k: &str) -> Result<Vec<String>> {
    match p.get(k) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::String(s)) => Ok(vec![s.clone()]),
        Some(Value::Array(a)) => {
            if a.len() > MAX_STRING_LIST {
                return Err(bad(cmd, format!("`{k}` must list at most {MAX_STRING_LIST} names")));
            }
            a.iter()
                .enumerate()
                .map(|(i, v)| {
                    v.as_str().map(str::to_string).ok_or_else(|| bad(cmd, format!("`{k}` must list names; the entry {} is {}", i + 1, json_brief(v))))
                })
                .collect()
        }
        Some(v) => Err(bad(cmd, format!("`{k}` must be a list of names; it is {}", json_brief(v)))),
    }
}

/// A list of keys, where an entry is a name or an id: a feature can be named or numbered, and
/// both kinds can sit in one list (#6651). The entries keep their JSON types, so a name that
/// looks like a number stays a name and resolves before an id (#9748).
///
/// A value of the wrong kind is refused, and so is an entry that is neither a name nor an id,
/// named by its position as in [`string_list`].
pub(crate) fn name_or_id_values<'a>(cmd: &str, p: &'a Value, k: &str) -> Result<&'a [Value]> {
    match p.get(k) {
        None | Some(Value::Null) => Ok(&[]),
        Some(v @ Value::String(_)) => Ok(std::slice::from_ref(v)),
        Some(Value::Array(a)) => {
            if a.len() > MAX_STRING_LIST {
                return Err(bad(cmd, format!("`{k}` must list at most {MAX_STRING_LIST} keys")));
            }
            if let Some((i, v)) = a.iter().enumerate().find(|(_, v)| !v.is_string() && !v.is_u64()) {
                return Err(bad(cmd, format!("`{k}` must list names or ids; the entry {} is {}", i + 1, json_brief(v))));
            }
            Ok(a)
        }
        Some(v) => Err(bad(cmd, format!("`{k}` must be a list of names or ids; it is {}", json_brief(v)))),
    }
}

/// A list of names read leniently: a value of the wrong kind reads as an empty list, and an
/// entry that is not a name is dropped.
///
/// Only for the parameters where an empty list is harmless: a preview that cannot fail, and a
/// list of ids that names nothing to act on. A command that acts on bodies reads its lists
/// with [`string_list`], so a wrong type is refused there.
pub fn string_list_or_default(p: &Value, k: &str) -> Vec<String> {
    match p.get(k) {
        Some(Value::Array(a)) => a.iter().take(MAX_STRING_LIST).filter_map(|v| v.as_str().map(str::to_string)).collect(),
        Some(Value::String(s)) => vec![s.clone()],
        _ => Vec::new(),
    }
}

/// A continuity word (`g0` … `g4`, [`kernel::Continuity::parse`]) for `what` (the key or entry
/// it was given as), refused when it is not a word and when `by` does not build that order: the
/// kernel's [`kernel::Construction`] table says which orders it does.
pub fn continuity(cmd: &str, v: Option<&Value>, what: &str, by: kernel::Construction) -> Result<kernel::Continuity> {
    let (lowest, highest) = by.orders();
    let g = v
        .and_then(Value::as_str)
        .and_then(kernel::Continuity::parse)
        .ok_or_else(|| bad(cmd, format!("{what} must be {}", kernel::Continuity::words(lowest, highest))))?;
    g.built_by(by).map_err(|e| match e {
        kernel::KernelError::Invalid(why) => bad(cmd, format!("{what}: {why}")),
        other => other.into(),
    })
}

/// Whether any text in `p` is shaped like a definition, `name = expression` (#4071), so the
/// design may hold one to store once the command has run (`Document::define_inline`). Looks at
/// most a bounded number of values deep into hostile input.
pub fn has_definition(p: &Value) -> bool {
    fn walk(v: &Value, budget: &mut usize) -> bool {
        if *budget == 0 {
            return false;
        }
        *budget -= 1;
        match v {
            Value::String(s) => s.len() <= 4096 && s.contains('=') && solidcraft_doc::expr::definition(s).is_some(),
            Value::Array(a) => a.iter().any(|x| walk(x, budget)),
            Value::Object(o) => o.values().any(|x| walk(x, budget)),
            _ => false,
        }
    }
    walk(p, &mut 100_000)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const CMD: &str = "solid.test";

    fn list(p: &Value) -> Result<Vec<String>> {
        string_list(CMD, p, "bodies")
    }

    fn refused(p: &Value) -> EngineError {
        list(p).expect_err("the parameter is refused")
    }

    fn keys(p: &Value) -> Result<Vec<Value>> {
        name_or_id_values(CMD, p, "features").map(<[Value]>::to_vec)
    }

    /// The values given for a number that no number parameter can use: out of range, or a
    /// text that names no number.
    fn unusable_numbers() -> [Value; 5] {
        [json!(1e9), json!(-1e9), json!(1e308), json!("NaN"), json!("inf")]
    }

    /// Every reader of a number parameter, given each unusable value: refused naming the
    /// parameter, never read as left out. A text reads as an expression for the expression
    /// readers, and evaluating it is refused.
    #[test]
    fn every_number_reader_refuses_a_value_it_cannot_use() {
        let doc = solidcraft_doc::Document::default();
        for v in unusable_numbers() {
            let p = json!({ "k": v.clone() });
            let names_k = |r: Result<()>| matches!(&r, Err(EngineError::BadParams { cmd, msg }) if cmd == CMD && msg.contains("`k`"));
            // `"NaN"` and `"inf"` were read as left out here, which defaulted a value that was
            // given. They name no number, so the parameter is refused, as the number is.
            assert!(names_k(opt_num(CMD, &p, "k").map(drop)), "opt_num {v}");
            assert!(names_k(req_num(CMD, &p, "k").map(drop)), "req_num {v}");
            for e in [opt_expr(CMD, &p, "k").map(|e| e.map(Expr::into_string)), req_expr(CMD, &p, "k").map(|e| Some(e.into_string()))]
                .into_iter()
                .chain([expr_item(CMD, "k", &v).map(|e| Some(e.into_string()))])
            {
                match (&v, e) {
                    (Value::String(_), Ok(Some(text))) => {
                        for kind in [solidcraft_doc::expr::Kind::Length, solidcraft_doc::expr::Kind::Angle, solidcraft_doc::expr::Kind::Unitless] {
                            assert!(doc.eval(&text, kind).is_err(), "{v} evaluates as {kind:?}");
                        }
                    }
                    (_, e) => assert!(names_k(e.map(drop)), "{v}"),
                }
            }
            if v.is_number() {
                for (n, point) in [(2, json!([0, v.clone()])), (3, json!([v.clone(), 0, 0])), (3, json!({"x": 0, "y": 0, "z": v.clone()}))] {
                    let p = json!({ "k": point.clone() });
                    let r = if n == 2 { opt_vec2(CMD, &p, "k").map(drop) } else { opt_vec3(CMD, &p, "k").map(drop) };
                    assert!(names_k(r), "{point}");
                }
            }
        }
        let long = json!({ "k": "1".repeat(5000) });
        assert!(opt_expr(CMD, &long, "k").is_err() && req_expr(CMD, &long, "k").is_err(), "a text too long to be an expression");
    }

    /// What reads as not given: a missing key and `null`, and the documented lenient kinds (a flag,
    /// a blank text, a list, an object, and a text where only a plain number goes), which the
    /// parameter check reports instead.
    #[test]
    fn only_a_missing_value_or_a_lenient_kind_reads_as_not_given() {
        for v in [Value::Null, json!(true), json!(""), json!("  "), json!([]), json!({})] {
            let p = json!({ "k": v.clone() });
            assert!(matches!(opt_num(CMD, &p, "k"), Ok(None)), "{v}");
            assert!(matches!(opt_expr(CMD, &p, "k"), Ok(None)), "{v}");
            assert!(req_num(CMD, &p, "k").is_err() && req_expr(CMD, &p, "k").is_err(), "{v} is no value for a required number");
        }
        assert!(matches!(opt_num(CMD, &json!({}), "k"), Ok(None)));
        let p = json!({ "k": 999_999_999.5, "e": " 2 mm " });
        assert_eq!(opt_num(CMD, &p, "k").ok().flatten(), Some(999_999_999.5));
        assert_eq!(opt_expr(CMD, &p, "k").ok().flatten().map(Expr::into_string).as_deref(), Some("999999999.5"));
        assert_eq!(opt_expr(CMD, &p, "e").ok().flatten().map(Expr::into_string).as_deref(), Some("2 mm"));
        // A text that is no number was given: refused, not read as left out (see
        // `a_text_given_for_a_plain_number_is_refused`).
        assert!(opt_num(CMD, &p, "e").is_err());
        assert!(req_num(CMD, &p, "e").is_err());
    }

    /// A number out of range sent as text is refused as the number is, in the same words.
    #[test]
    fn an_out_of_range_number_sent_as_text_is_refused_as_the_number_is() {
        for (text, number) in [("1e10", 1e10), ("-1e9", -1e9), (" 2e12 ", 2e12), ("1e400", f64::INFINITY)] {
            let as_text = opt_num(CMD, &json!({ "k": text }), "k").err().map(|e| e.to_string());
            assert!(as_text.as_deref().is_some_and(|e| e.contains("`k`") && e.contains("between -1e9 and 1e9")), "{text}: {as_text:?}");
            if number.is_finite() {
                let as_number = opt_num(CMD, &json!({ "k": number }), "k").err().map(|e| e.to_string());
                assert!(as_number.is_some_and(|e| e.contains("between -1e9 and 1e9")), "{number}");
            }
            assert!(req_num(CMD, &json!({ "k": text }), "k").is_err(), "{text}");
        }
    }

    /// A text given for a plain number that is no number is refused naming the parameter, never
    /// read as left out, which would give the parameter its default. Derivation: `"1e9*2"`,
    /// `"abc"`, `"NaN"` and a text over 4096 bytes spell no number, so there is nothing to read.
    /// A text that spells one (`"5"`) is no number either: it read as left out, which gave a
    /// `scale` of `"2"` the default 1, so it is refused too (a required number refused it already).
    #[test]
    fn a_text_given_for_a_plain_number_is_refused() {
        // A text that spells a number is no number either: it was read as left out, which gave the
        // parameter its default (a `scale` of `"2"` inserted at 1). Refused naming the key, as a
        // text that spells nothing is; a required number refuses it as it did.
        for text in ["5", "999999999", "1e8", " -2.5 ", "2"] {
            let p = json!({ "k": text });
            let e = opt_num(CMD, &p, "k").err().map(|e| e.to_string());
            assert!(e.as_deref().is_some_and(|e| e.contains("`k`") && e.contains("not a text")), "{text}: {e:?}");
            assert!(req_num(CMD, &p, "k").is_err(), "{text}");
            let wording = opt_num_or(CMD, &p, "k", "`k` must be a thing").err().map(|e| e.to_string());
            assert!(wording.as_deref().is_some_and(|e| e.contains("`k` must be a thing")), "{text}: {wording:?}");
        }
        for text in ["NaN", "inf", "-infinity", "abc", "1e9*2", "5 mm"] {
            let e = opt_num(CMD, &json!({ "k": text }), "k").err().map(|e| e.to_string());
            assert!(e.as_deref().is_some_and(|e| e.contains("`k`") && e.contains("must be a number")), "{text}: {e:?}");
        }
        let long = json!({ "k": "1".repeat(5000) });
        let e = opt_num(CMD, &long, "k").err().map(|e| e.to_string());
        assert!(e.as_deref().is_some_and(|e| e.contains("`k`") && e.contains("4096 bytes")), "{e:?}");
        assert!(matches!(opt_num(CMD, &json!({ "k": null }), "k"), Ok(None)));
        assert!(matches!(opt_num(CMD, &json!({ "k": "" }), "k"), Ok(None)), "a blank text is lenient, as before");
        let wording = opt_num_or(CMD, &json!({ "k": "abc" }), "k", "`k` must be a thing").err().map(|e| e.to_string());
        assert!(wording.as_deref().is_some_and(|e| e.contains("`k` must be a thing")), "{wording:?}");
    }

    /// An optional point is a point or it is refused naming the key and the command: a text
    /// coordinate, a non-finite or out-of-range number, the wrong length or a value of another
    /// kind is never dropped to the origin or to a default.
    #[test]
    fn an_optional_point_is_a_point_or_refused_naming_the_key() {
        for v in [
            json!(["1e300", 50]),
            json!({"x": "1e300", "y": 50}),
            json!(["NaN", 50]),
            json!([1e300, 50]),
            json!({"x": 1e300, "y": 50}),
            json!([1e9, 0]),
            json!([50, 50, 1e300]),
            json!([1]),
            json!([1, 2, 3]),
            json!([null, 0]),
            json!({"x": 1}),
            json!({"x": 1, "y": "2"}),
            json!("here"),
            json!(true),
            json!([[1], {"x": [1e300]}]),
        ] {
            let p = json!({ "k": v.clone() });
            let e = opt_vec2(CMD, &p, "k").err().map(|e| e.to_string());
            assert!(e.as_deref().is_some_and(|e| e.contains("`k`") && e.contains(CMD)), "opt_vec2 {v}: {e:?}");
            assert!(req_vec2(CMD, &p, "k").is_err(), "req_vec2 {v}");
        }
        for v in [json!([1, 2]), json!([1, 2, 1e9]), json!([1, 2, "3"]), json!({"x": 1, "y": 2}), json!({"x": 1, "y": 2, "z": 1e300}), json!("face")]
        {
            let p = json!({ "k": v.clone() });
            let e = opt_vec3(CMD, &p, "k").err().map(|e| e.to_string());
            assert!(e.as_deref().is_some_and(|e| e.contains("`k`") && e.contains(CMD)), "opt_vec3 {v}: {e:?}");
        }
        // A key that is also read as a name or per-coordinate expressions leaves those to the caller.
        for other in [json!("face"), json!([1, 2, "x"]), json!({"face": "F3"})] {
            assert!(matches!(opt_vec3_or_other(CMD, &json!({"k": other.clone()}), "k"), Ok(None)), "{other}");
        }
        assert!(opt_vec3_or_other(CMD, &json!({"k": [1, 2, 1e300]}), "k").is_err());
        let p = json!({ "k": null });
        assert!(matches!(opt_vec2(CMD, &p, "k"), Ok(None)) && matches!(opt_vec3(CMD, &p, "k"), Ok(None)));
        assert!(matches!(opt_vec2(CMD, &json!({}), "k"), Ok(None)));
        let ok = |v: Value| opt_vec2(CMD, &json!({ "k": v }), "k").ok().flatten();
        assert_eq!(ok(json!([50, -2.5])), Some(Vec2::new(50.0, -2.5)));
        assert_eq!(ok(json!({"x": 1, "y": 2, "z": "ignored"})), Some(Vec2::new(1.0, 2.0)));
        assert_eq!(ok(json!([999_999_999.5, 0])), Some(Vec2::new(999_999_999.5, 0.0)));
        assert_eq!(opt_vec3(CMD, &json!({"k": [1, 2, 3]}), "k").ok().flatten(), Some(Vec3::new(1.0, 2.0, 3.0)));
    }

    /// The readers for places, moves and directions read numbers the same way (#23215). A
    /// direction may be zero here: whether that is allowed is each caller's check.
    #[test]
    fn places_moves_and_directions_read_numbers_the_same_way() {
        for v in [
            json!([1, 2, 3]),
            json!([0, 0, 0]),
            json!({"x": 1, "y": 2, "z": 3}),
            json!([1, 2]),
            json!(["2 in", 0, 0]),
            json!([f64::MAX, 0, 0]),
            json!("X"),
        ] {
            assert_eq!(move3(&v), vec3(&v), "{v}");
            assert_eq!(direction3(&v), vec3(&v), "{v}");
        }
        for v in [json!([1, 2]), json!([0, 0]), json!({"x": 1, "y": 2}), json!([1, 2, 3]), json!(["2 in", 0])] {
            assert_eq!(move2(&v), vec2(&v), "{v}");
            assert_eq!(direction2(&v), vec2(&v), "{v}");
        }
        assert_eq!(req_move2(CMD, &json!({"t": [1, 2]}), "t").ok(), Some(Vec2::new(1.0, 2.0)));
        // Both refuse unit text; the move's message calls it a move.
        let err = req_move2(CMD, &json!({"t": "1 mm"}), "t").expect_err("unit text is refused");
        assert!(req_vec2(CMD, &json!({"t": "1 mm"}), "t").is_err(), "unit text is refused as a point too");
        assert!(err.to_string().contains("`t` must be a move [x, y]"), "{err}");
    }

    #[test]
    fn a_missing_parameter_is_an_empty_list() {
        assert_eq!(list(&json!({})).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn null_is_an_empty_list_as_the_schema_contract_says() {
        // The contract declares these parameters optional: `null` is absent, as for `str_`.
        assert_eq!(list(&json!({"bodies": null})).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn a_list_of_names_is_read_as_it_is() {
        assert_eq!(list(&json!({"bodies": ["Base", "Other"]})).unwrap(), ["Base", "Other"]);
        assert_eq!(list(&json!({"bodies": []})).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn a_single_name_is_read_as_a_list_of_one() {
        assert_eq!(list(&json!({"bodies": "Base"})).unwrap(), ["Base"]);
    }

    #[test]
    fn a_value_of_the_wrong_kind_is_refused() {
        for value in [json!(42), json!(true), json!({"body": "Base"}), json!([["Base"]])] {
            let err = refused(&json!({"bodies": value.clone()}));
            assert!(matches!(&err, EngineError::BadParams { cmd, msg } if cmd == CMD && msg.contains("bodies")), "{value}: {err}");
        }
    }

    #[test]
    fn an_entry_that_is_not_a_name_is_refused() {
        for value in [json!(["Base", 7]), json!(["Base", null]), json!(["Base", {"body": "Base"}]), json!(["Base", ["Base"]])] {
            let err = refused(&json!({"bodies": value.clone()}));
            assert!(matches!(&err, EngineError::BadParams { cmd, msg } if cmd == CMD && msg.contains("bodies")), "{value}: {err}");
        }
    }

    #[test]
    fn the_entry_that_is_not_a_name_is_named_by_its_position() {
        let err = refused(&json!({"bodies": ["Base", "Other", 7]}));
        let EngineError::BadParams { msg, .. } = &err else {
            panic!("{err}");
        };
        assert!(msg.contains("bodies") && msg.contains("3") && msg.contains("7"), "{err}");
    }

    #[test]
    fn a_list_of_the_maximum_length_is_read_and_a_longer_one_is_refused() {
        let names: Vec<String> = (0..MAX_STRING_LIST).map(|i| format!("Body{i}")).collect();
        assert_eq!(list(&json!({"bodies": names.clone()})).unwrap().len(), MAX_STRING_LIST);
        let mut too_many = names;
        too_many.push("OneMore".to_string());
        let err = refused(&json!({"bodies": too_many}));
        assert!(matches!(&err, EngineError::BadParams { cmd, .. } if cmd == CMD), "{err}");
    }

    #[test]
    fn the_lenient_reader_drops_what_it_cannot_read() {
        assert_eq!(string_list_or_default(&json!({"bodies": 7}), "bodies"), Vec::<String>::new());
        assert_eq!(string_list_or_default(&json!({"bodies": ["Base", 7]}), "bodies"), ["Base"]);
        assert_eq!(string_list_or_default(&json!({"bodies": "Base"}), "bodies"), ["Base"]);
    }

    #[test]
    fn a_list_of_names_or_ids_is_read_in_the_order_given() {
        assert_eq!(keys(&json!({"features": ["Base", 3]})).unwrap(), [json!("Base"), json!(3)]);
        assert_eq!(keys(&json!({"features": [3, "Base"]})).unwrap(), [json!(3), json!("Base")]);
        // A name that looks like a number stays a name.
        assert_eq!(keys(&json!({"features": ["3"]})).unwrap(), [json!("3")]);
        assert_eq!(keys(&json!({"features": "Base"})).unwrap(), [json!("Base")]);
        assert_eq!(keys(&json!({})).unwrap(), Vec::<Value>::new());
    }

    #[test]
    fn an_entry_that_is_neither_a_name_nor_an_id_is_refused() {
        for value in [json!(true), json!({"id": 3}), json!(["Base"]), json!(3.5), json!(-1)] {
            let err = keys(&json!({"features": [value.clone()]})).expect_err("the entry is refused");
            assert!(matches!(&err, EngineError::BadParams { cmd, msg } if cmd == CMD && msg.contains("features")), "{value}: {err}");
        }
    }

    #[test]
    fn a_list_of_keys_of_the_wrong_kind_is_refused() {
        for value in [json!(42), json!(true), json!({"body": "Base"})] {
            let err = keys(&json!({"features": value.clone()})).expect_err("the parameter is refused");
            assert!(matches!(&err, EngineError::BadParams { cmd, msg } if cmd == CMD && msg.contains("features")), "{value}: {err}");
        }
    }
}
