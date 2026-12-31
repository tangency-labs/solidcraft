//! Helpers to read hostile JSON parameters.

use cad_values::{Vec2, Vec3};
use serde_json::Value;
use solidcraft_doc::ids::ObjectId;
use solidcraft_doc::{Expr, FeatureId, PatternAddress, PatternMemberIdentity, PatternMemberKey, PatternStep};

use crate::{EngineError, Result, kernel};

pub fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.to_string(), msg: msg.into() }
}

/// Resolve a reference only when one item matches. Callers retain their own name/id precedence;
/// a repeated name reports every matching id instead of choosing an arbitrary item.
pub(crate) fn unique_reference<I: Ord + ToString, T>(
    cmd: &str,
    kind: &str,
    key: &str,
    mut matches: impl Iterator<Item = (I, T)>,
) -> Result<Option<T>> {
    let Some((first_id, first)) = matches.next() else { return Ok(None) };
    if let Some((second_id, _)) = matches.next() {
        let mut ids = vec![first_id, second_id];
        ids.extend(matches.map(|(id, _)| id));
        ids.sort_unstable();
        let ids = ids.iter().map(I::to_string).collect::<Vec<_>>().join(", ");
        return Err(bad(cmd, format!("ambiguous {kind} `{key}`; matching IDs: {ids}; use a numeric {kind} ID")));
    }
    Ok(Some(first))
}

/// The index of the item `key` names, among `items` given as (id, name). A number is an id first
/// and a name only when no item has that id; a text is a name first and an id only when no item
/// has that name. A name several items share is refused, naming their ids. `None` when no item
/// matches, or when `key` is neither a number nor a text.
pub(crate) fn item_index<'a>(cmd: &str, kind: &str, key: &Value, items: impl Iterator<Item = (ObjectId, &'a str)> + Clone) -> Result<Option<usize>> {
    let (key, id_first) = match key {
        Value::Number(n) => (n.to_string(), true),
        Value::String(x) => (x.clone(), false),
        _ => return Ok(None),
    };
    let by_id = items.clone().position(|(id, _)| id.to_string() == key);
    if id_first && by_id.is_some() {
        return Ok(by_id);
    }
    let named = items.enumerate().filter(|(_, (_, name))| *name == key).map(|(i, (id, _))| (id, i));
    Ok(unique_reference(cmd, kind, &key, named)?.or(by_id))
}

/// Why `v` holds a real number a design file cannot hold (more than
/// [`solidcraft_doc::format::MAX_REAL`] either way), naming where in `v` it is, or `None` when it
/// holds none. Whole numbers (ids, paths, counters) are not real numbers and are left. For a saved
/// reference that a command takes whole: a point in it that is far out is taken, saved into the
/// feature, and the design then does not open again.
pub(crate) fn real_beyond_the_file(v: &Value) -> Option<String> {
    fn walk(v: &Value, at: &mut String) -> Option<String> {
        match v {
            Value::Number(n) => n.as_f64().filter(|x| n.is_f64() && !(x.is_finite() && x.abs() <= solidcraft_doc::format::MAX_REAL)).map(|x| {
                format!(
                    "`{}` is {x:e}, past what a design file holds ({:e} either way); a design with it would not open again",
                    at.trim_start_matches('.'),
                    solidcraft_doc::format::MAX_REAL
                )
            }),
            Value::Array(a) => a.iter().enumerate().find_map(|(i, x)| {
                let n = at.len();
                at.push_str(&format!("[{i}]"));
                let found = walk(x, at);
                at.truncate(n);
                found
            }),
            Value::Object(o) => o.iter().find_map(|(k, x)| {
                let n = at.len();
                at.push('.');
                at.push_str(k);
                let found = walk(x, at);
                at.truncate(n);
                found
            }),
            _ => None,
        }
    }
    walk(v, &mut String::new())
}

pub fn finite(x: f64) -> Option<f64> {
    (x.is_finite() && x.abs() < 1e9).then_some(x)
}

pub fn num(p: &Value, k: &str) -> Option<f64> {
    p.get(k).and_then(Value::as_f64).and_then(finite)
}

/// A number as [`num`] reads it, but without its limit of 1e9: a number of any size is still a
/// number. For a setting that a range check or a clamp follows, so that a huge value meets that
/// check and its message, instead of being read as left out and replaced by the default.
pub fn num_any(p: &Value, k: &str) -> Option<f64> {
    p.get(k).and_then(Value::as_f64).filter(|x| x.is_finite())
}

pub fn str_<'a>(p: &'a Value, k: &str) -> Option<&'a str> {
    p.get(k).and_then(Value::as_str)
}

/// The scale factors a sketch command accepts: more than 1e-9 and less than 1e6.
pub fn scale_in_range(k: f64) -> bool {
    k > 1e-9 && k < 1e6
}

/// Why a scale factor under `key` was refused: a positive number outside the limits is named as
/// such, instead of being called "not positive".
pub fn scale_problem(key: &str, v: Option<&Value>) -> String {
    match v.and_then(Value::as_f64) {
        Some(k) if k > 0.0 && k.is_finite() => format!("`{key}` must be between 1e-9 and 1e6 (more than 1e-9, less than 1e6)"),
        _ => format!("`{key}` must be a positive number"),
    }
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

/// The places listed under `k`: none when it is left out (or null), and nothing when it isn't a
/// list or an entry isn't a place, so a slip is refused rather than skipped or read as "all".
pub fn listed_points(p: &Value, k: &str) -> Option<Vec<Vec3>> {
    match p.get(k) {
        None | Some(Value::Null) => Some(Vec::new()),
        Some(v) => v.as_array()?.iter().map(vec3).collect(),
    }
}

/// A place that may be left out (or null), read as [`vec2`]. Anything else that is not two
/// numbers is refused rather than read as zero.
pub fn opt_vec2(cmd: &str, p: &Value, k: &str) -> Result<Option<Vec2>> {
    match p.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => vec2(v).map(Some).ok_or_else(|| bad(cmd, format!("`{k}` must be a point [x, y] of numbers (each below 1e9 in size)"))),
    }
}

/// [`opt_vec2`] in space.
pub fn opt_vec3(cmd: &str, p: &Value, k: &str) -> Result<Option<Vec3>> {
    match p.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => vec3(v).map(Some).ok_or_else(|| bad(cmd, format!("`{k}` must be a point [x, y, z] of numbers (each below 1e9 in size)"))),
    }
}

pub fn req_vec2(cmd: &str, p: &Value, k: &str) -> Result<Vec2> {
    p.get(k).and_then(vec2).ok_or_else(|| bad(cmd, format!("`{k}` must be a point [x, y] of numbers (each below 1e9 in size)")))
}

pub fn req_vec3(cmd: &str, p: &Value, k: &str) -> Result<Vec3> {
    p.get(k).and_then(vec3).ok_or_else(|| bad(cmd, format!("`{k}` must be a point [x, y, z]")))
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
    p.get(k).and_then(move2).ok_or_else(|| bad(cmd, format!("`{k}` must be a move [x, y] of numbers (each below 1e9 in size)")))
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

/// An expression parameter: a number (mm or degrees by context) or an expression string.
pub fn expr(p: &Value, k: &str) -> Option<Expr> {
    match p.get(k)? {
        Value::Number(n) => number_text(n).map(Expr::new),
        Value::String(s) if !s.trim().is_empty() && s.len() <= 4096 => Some(Expr::new(s.trim())),
        _ => None,
    }
}

/// What a message says of a number [`num`] refuses for its size.
const NUMBER_RANGE: &str = "must be a number between -1e9 and 1e9";

/// Whether `v` is a number, for a message about a value [`num`] has refused: it is one that is
/// too large for it, so the message must not say it isn't a number.
pub fn out_of_range(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::Number(n)) if n.as_f64().is_some_and(f64::is_finite))
}

/// Why `v` isn't a plain number, for the message: a number out of range says so, as
/// [`expr_problem`] does for an expression parameter, rather than that it isn't a number.
pub fn number_problem(v: Option<&Value>) -> &'static str {
    if out_of_range(v) { NUMBER_RANGE } else { "must be a number" }
}

/// Why `v` isn't an expression parameter, for the message: a number out of range or a text too
/// long says so, rather than that it isn't a number or an expression at all.
pub fn expr_problem(v: Option<&Value>) -> &'static str {
    match v {
        Some(Value::Number(n)) if n.as_f64().is_some_and(f64::is_finite) => NUMBER_RANGE,
        Some(Value::String(s)) if s.len() > 4096 => "must be an expression of at most 4096 characters",
        _ => "must be a number or an expression",
    }
}

pub fn req_expr(cmd: &str, p: &Value, k: &str) -> Result<Expr> {
    expr(p, k).ok_or_else(|| bad(cmd, format!("`{k}` {}", expr_problem(p.get(k)))))
}

/// A pattern can place at most this many instances.
pub(crate) const MAX_PATTERN_SKIP: usize = solidcraft_doc::MAX_PATTERN_INSTANCES;
pub(crate) const MAX_PATTERN_MEMBERS: usize = 100_000;
pub(crate) const MAX_PATTERN_STEPS: usize = 9;

/// A public placement number or a saved canonical placement address.
fn pattern_address(v: &Value) -> Option<PatternAddress> {
    if let Some(number) = v.as_u64() {
        let number = usize::try_from(number).ok()?;
        return (2..=MAX_PATTERN_SKIP).contains(&number).then_some(PatternAddress::Ordinal(number));
    }
    let entries = v.as_array()?;
    if !(1..=MAX_PATTERN_STEPS).contains(&entries.len()) {
        return None;
    }
    let coordinate = |v: &Value| usize::try_from(v.as_u64()?).ok().filter(|&n| n < MAX_PATTERN_SKIP);
    let mut steps = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let [feature, row, column] = entry.as_array()?.as_slice() else { return None };
        let feature = FeatureId(feature.as_u64()?);
        let (row, column) = (coordinate(row)?, coordinate(column)?);
        if (index == 0) != (feature == FeatureId::DANGLING) || (row == 0 && column == 0) {
            return None;
        }
        steps.push(PatternStep(feature, row, column));
    }
    Some(PatternAddress::Steps(steps))
}

/// Whole placements to skip. The original is number 1 and cannot be omitted.
pub(crate) fn pattern_skip(v: &Value) -> std::result::Result<Vec<PatternAddress>, &'static str> {
    let items = v.as_array().ok_or("`skip` must list instance numbers, such as [2, 5], or saved placement addresses")?;
    if items.len() > MAX_PATTERN_SKIP {
        return Err("`skip` must contain at most 10000 entries");
    }
    let mut skip = items
        .iter()
        .map(|item| {
            pattern_address(item).ok_or(
                "`skip` must list whole instance numbers from 2 to 10000 or valid placement addresses. Instance 1 is the original and always stays",
            )
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    skip.sort_unstable();
    skip.dedup();
    Ok(skip)
}

/// Sources are resolved against the document after structural contract validation.
#[derive(Debug)]
pub(crate) struct PatternMemberParam {
    pub address: PatternAddress,
    pub source: Value,
    pub member: PatternMemberKey,
}

pub(crate) fn pattern_skip_members(v: &Value) -> std::result::Result<Vec<PatternMemberParam>, &'static str> {
    const WRONG: &str = "`skip_members` must list [placement, source feature name or ID, member] triples. Placements start at 2; members are zero-based indices or saved stable identities";
    let entries = v.as_array().ok_or(WRONG)?;
    if entries.len() > MAX_PATTERN_MEMBERS {
        return Err("`skip_members` lists too many copies");
    }
    entries
        .iter()
        .map(|entry| {
            let [address, source, member] = entry.as_array().ok_or(WRONG)?.as_slice() else { return Err(WRONG) };
            let address = pattern_address(address).ok_or(WRONG)?;
            if !(source.as_u64().is_some() || source.as_str().is_some_and(|name| !name.trim().is_empty() && name.len() <= 4096)) {
                return Err(WRONG);
            }
            let member: PatternMemberKey = serde_json::from_value(member.clone()).map_err(|_| WRONG)?;
            let name = |text: &str| !text.is_empty() && text.len() <= 4096;
            let valid = match &member {
                PatternMemberKey::Index(index) => *index < MAX_PATTERN_MEMBERS,
                PatternMemberKey::Stable(PatternMemberIdentity::Single) => true,
                PatternMemberKey::Stable(PatternMemberIdentity::SketchPoint { point, .. }) => name(point),
                PatternMemberKey::Stable(PatternMemberIdentity::Profile { curves, .. }) => {
                    !curves.is_empty() && curves.len() <= MAX_STRING_LIST && curves.iter().all(|curve| name(curve))
                }
                PatternMemberKey::Stable(PatternMemberIdentity::Body { body, path }) => name(body) && path.len() <= 64,
            };
            if !valid {
                return Err(WRONG);
            }
            Ok(PatternMemberParam { address, source: source.clone(), member })
        })
        .collect()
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

/// The entries of a list of names as [`string_list`] takes it, unread: one name given without a
/// list is a list of one. Anything else has none.
pub fn name_entries(v: Option<&Value>) -> &[Value] {
    match v {
        Some(one @ Value::String(_)) => std::slice::from_ref(one),
        Some(Value::Array(list)) => list,
        _ => &[],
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
/// it was given as), refused when it is not a word and when neither the active kernel nor
/// solidcore, its fallback, builds that order ([`kernel::built_by`]).
pub fn continuity(cmd: &str, v: Option<&Value>, what: &str, by: kernel::Construction) -> Result<kernel::Continuity> {
    let levels = kernel::continuity_levels(by);
    let (lowest, highest) = (levels.lowest, levels.highest);
    let g = v
        .and_then(Value::as_str)
        .and_then(kernel::Continuity::parse)
        .ok_or_else(|| bad(cmd, format!("{what} must be {}", kernel::Continuity::words(lowest, highest))))?;
    kernel::built_by(g, by).map_err(|kernel::api::NotBuilt(why)| bad(cmd, format!("{what}: {why}")))
}

/// Whether any text in `p` is shaped like a definition, `name = expression` (#4071) or
/// `(name = expression) / 2`, so the
/// design may hold one to store once the command has run (`Document::define_inline`). Looks at
/// most a bounded number of values deep into hostile input.
pub fn has_definition(p: &Value) -> bool {
    fn walk(v: &Value, budget: &mut usize) -> bool {
        if *budget == 0 {
            return false;
        }
        *budget -= 1;
        match v {
            Value::String(s) => {
                use solidcraft_doc::expr::{definition, halved_definition, sized_definition};
                // Also a radius typed as `(name = expression) / 2`, as a diameter is kept (#34233), and a
                // Scale's factor given as the size it was kept from.
                s.len() <= 4096 && s.contains('=') && (definition(s).is_some() || halved_definition(s).is_some() || sized_definition(s).is_some())
            }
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

    /// A number of 1e9 or more is a number for `num_any`, though `num` reads it as left out.
    #[test]
    fn a_number_of_any_size_is_read_by_num_any_but_not_by_num() {
        for (value, any) in [
            (json!(1e9), Some(1e9)),
            (json!(-1e12), Some(-1e12)),
            (json!(1e300), Some(1e300)),
            (json!(5), Some(5.0)),
            (json!("5"), None),
            (json!(null), None),
        ] {
            assert_eq!(num_any(&json!({"k": value}), "k"), any, "{value}");
        }
        assert_eq!(num(&json!({"k": 1e9}), "k"), None);
        assert_eq!(num_any(&json!({}), "k"), None);
    }

    fn list(p: &Value) -> Result<Vec<String>> {
        string_list(CMD, p, "bodies")
    }

    fn refused(p: &Value) -> EngineError {
        list(p).expect_err("the parameter is refused")
    }

    fn keys(p: &Value) -> Result<Vec<Value>> {
        name_or_id_values(CMD, p, "features").map(<[Value]>::to_vec)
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
        assert!(err.to_string().contains("`t` must be a move [x, y] of numbers (each below 1e9 in size)"), "{err}");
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
