//! Contract and reply types for `inspect.sweep_clearance` in `cmd/sweep_clearance.rs` (#24073).

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::types::{Direction3, IdOrName, StringList};
use crate::params;

/// Most positions one sweep takes: each is a clearance check.
pub const MAX_STEPS: usize = 1000;
/// Most entries `ignore_after_contact` lists.
pub const MAX_IGNORED: usize = 10_000;

/// A finite number below 1e9 in size, as the handler reads it (`params::num`).
fn number<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    Value::deserialize(d)?.as_f64().and_then(params::finite).ok_or_else(|| D::Error::custom("must be a finite number"))
}

fn number_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "number", "exclusiveMinimum": -1e9, "exclusiveMaximum": 1e9})
}

/// A number above 0 and below 1e9, as the handler reads `step`.
fn step<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    Value::deserialize(d)?.as_f64().and_then(params::finite).filter(|x| *x > 0.0).ok_or_else(|| D::Error::custom("must be a number above 0"))
}

fn step_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "number", "exclusiveMinimum": 0, "exclusiveMaximum": 1e9})
}

/// An optional number from 0 to `max` (`null` as left out), or above 0 when `above` is set.
macro_rules! optional_up_to {
    ($read:ident, $schema:ident, $key:literal, $max:expr, $above:expr) => {
        fn $read<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
            match Value::deserialize(d)? {
                Value::Null => Ok(None),
                v => v
                    .as_f64()
                    .and_then(params::finite)
                    .filter(|x| (0.0..=$max).contains(x) && (!$above || *x > 0.0))
                    .map(Some)
                    .ok_or_else(|| {
                        D::Error::custom(if $above {
                            format!("`{}` must be a number above 0 and at most {}", $key, $max)
                        } else {
                            format!("`{}` must be a number from 0 to {}", $key, $max)
                        })
                    }),
            }
        }

        fn $schema(_: &mut SchemaGenerator) -> Schema {
            if $above {
                json_schema!({"type": ["number", "null"], "exclusiveMinimum": 0, "maximum": f64::min($max, 1e9), "exclusiveMaximum": 1e9})
            } else {
                json_schema!({"type": ["number", "null"], "minimum": 0, "maximum": f64::min($max, 1e9), "exclusiveMaximum": 1e9})
            }
        }
    };
}

optional_up_to!(clearance, clearance_schema, "clearance", super::clearance::MAX_CLEARANCE, false);
optional_up_to!(contact_tolerance, contact_tolerance_schema, "contact_tolerance", 1e6_f64, true);

/// The least `gap_tolerance` (mm): a gap is measured to a millionth of a millimetre.
pub const MIN_GAP_TOLERANCE: f64 = 1e-5;
/// The largest `gap_tolerance` (mm).
pub const MAX_GAP_TOLERANCE: f64 = 1e6;

/// `gap_tolerance` as the handler reads it (`null` as left out).
fn gap_tolerance<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        v => v
            .as_f64()
            .filter(|x| (MIN_GAP_TOLERANCE..=MAX_GAP_TOLERANCE).contains(x))
            .map(Some)
            .ok_or_else(|| D::Error::custom(format!("`gap_tolerance` must be a number from {MIN_GAP_TOLERANCE} to {MAX_GAP_TOLERANCE}"))),
    }
}

fn gap_tolerance_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["number", "null"], "minimum": MIN_GAP_TOLERANCE, "maximum": MAX_GAP_TOLERANCE})
}

/// Slide an occurrence along a direction, or drive one of its joints, in steps, and report at
/// each step which bodies it overlaps or comes closer to than `clearance`. The design is not
/// changed: every position is tried on a copy. Give `direction` or `joint`, not both.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SweepClearanceParams {
    /// The occurrence that moves: its id or name.
    pub occurrence: IdOrName,
    /// The direction of a pure translation, `[x, y, z]`: `from`, `to` and `step` are then
    /// distances along it, in mm, from where the occurrence is.
    #[serde(default)]
    pub direction: Option<Direction3>,
    /// The joint to drive instead: its id or name. `from`, `to` and `step` are then values of
    /// its first coordinate, as `joint.drive` takes them (degrees for an angle, mm for a distance).
    #[serde(default)]
    pub joint: Option<IdOrName>,
    /// Where the sweep starts (a distance along `direction`, or a joint value).
    #[serde(deserialize_with = "number")]
    #[schemars(schema_with = "number_schema")]
    pub from: f64,
    /// Where the sweep ends.
    #[serde(deserialize_with = "number")]
    #[schemars(schema_with = "number_schema")]
    pub to: f64,
    /// The distance between two tried positions, above 0; the last is `to`, even when it is not
    /// a whole number of steps away. At most 1000 positions.
    #[serde(deserialize_with = "step")]
    #[schemars(schema_with = "step_schema")]
    pub step: f64,
    /// What the occurrence is checked against: bodies, or occurrences (each means the bodies
    /// under it), by name. Default: every other body.
    #[serde(default)]
    pub against: Option<StringList>,
    /// The bodies of the occurrence that are checked, by name, or occurrences inside it: the rest
    /// of it moves with them and is neither checked nor an `against` body. Default: every body of
    /// the occurrence. A few bodies of a large moving occurrence cost far fewer pairs and boxes.
    #[serde(default)]
    pub bodies: Option<StringList>,
    /// A pair counts as in contact when it overlaps or is closer than this, in mm: 0 to
    /// 1 000 000 (default 0: overlaps only).
    #[serde(default, deserialize_with = "clearance")]
    #[schemars(schema_with = "clearance_schema")]
    pub clearance: Option<f64>,
    /// Refine the position of each pair's first contact by bisection between the last position
    /// that was clear and the first that was not, until the interval is no longer than this, in mm
    /// (or degrees for a joint that turns).
    #[serde(default, deserialize_with = "contact_tolerance")]
    #[schemars(schema_with = "contact_tolerance_schema")]
    pub contact_tolerance: Option<f64>,
    /// Bodies, occurrences or `[a, b]` pairs of them that are not reported after their first
    /// contact: such a pair is not tried again once it touched.
    #[serde(default)]
    pub ignore_after_contact: Option<IgnoreList>,
    /// Follow every pair between the positions too, until its least gap over the whole sweep, and
    /// every stretch where it is closer than `clearance`, are known to this, in mm. More positions
    /// are measured where the gaps at two of them and the travel between do not rule a closer pass
    /// out, so `step` may be coarse. The pair that comes nearest is then listed even when it stays
    /// farther apart than `clearance`, and mesh bodies are checked too, on their triangles. Left
    /// out, and for a joint that turns: only the positions `step` names are measured. The reply for
    /// such a joint is not `certain`.
    #[serde(default, deserialize_with = "gap_tolerance")]
    #[schemars(schema_with = "gap_tolerance_schema")]
    pub gap_tolerance: Option<f64>,
}

/// `ignore_after_contact`: names, and `[a, b]` pairs of names, at most [`MAX_IGNORED`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IgnoreList(pub Vec<Value>);

impl<'de> Deserialize<'de> for IgnoreList {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let fail = || D::Error::custom("must be a list of names and [a, b] pairs of names");
        let entries = match Value::deserialize(d)? {
            Value::String(s) => vec![Value::String(s)],
            Value::Array(a) if a.len() > MAX_IGNORED => return Err(D::Error::custom(format!("must have at most {MAX_IGNORED} items"))),
            Value::Array(a) => a,
            _ => return Err(fail()),
        };
        for v in &entries {
            let ok = match v {
                Value::String(_) => true,
                Value::Array(two) => matches!(two.as_slice(), [Value::String(_), Value::String(_)]),
                _ => false,
            };
            if !ok {
                return Err(fail());
            }
        }
        Ok(IgnoreList(entries))
    }
}

impl JsonSchema for IgnoreList {
    fn schema_name() -> Cow<'static, str> {
        "IgnoreList".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Names, and [a, b] pairs of names.",
            "anyOf": [
                {"type": "string"},
                {
                    "type": "array",
                    "items": {
                        "anyOf": [
                            {"type": "string"},
                            {"type": "array", "items": {"type": "string"}, "minItems": 2, "maxItems": 2}
                        ]
                    },
                    "maxItems": MAX_IGNORED
                }
            ]
        })
    }
}

/// What `inspect.sweep_clearance` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SweepClearance {
    /// The pairs tested (a body of the moving occurrence and another body), the nearest first.
    pub pairs: Vec<SweepPair>,
    /// The pairs declared intended, for the session (`inspect.interference`'s `exclude_pairs`
    /// with a reason) or saved in the design (`assembly.intended_contact.add`): not tested.
    /// Absent when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub intended: Vec<super::motion_analysis::DeclaredPair>,
    /// The bodies of the moving occurrence that `bodies` left out: they move with it, but none
    /// of their pairs was tested. Absent when `bodies` is not given or names them all.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_checked: Vec<String>,
    /// How many positions the sweep tried.
    pub steps: usize,
    /// How many pairs were tested: those whose swept boxes meet.
    pub pairs_tested: usize,
    /// How many pairs were left out because their swept boxes stay apart by more than the
    /// clearance. With `gap_tolerance`, also by more than the least gap found; where that is not
    /// known of every one of them, `sampling` says so.
    pub pairs_culled: usize,
    /// How many pair measurements were made in all (a pair at a position, bisection included).
    pub measurements: usize,
    /// Present, true, when the measurements ran out before every `first_contact` was refined to
    /// `contact_tolerance`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub refinement_truncated: bool,
    /// How long it took (ms).
    pub elapsed_ms: f64,
    /// What was measured: only the positions tried (how many, at most how far apart), so a closer
    /// pass between two positions is not ruled out; with `gap_tolerance`, also between them, and
    /// why a pair in `pairs_culled` could matter all the same, where one could.
    pub sampling: String,
    /// With `gap_tolerance`: whether every pair's least gap and stretches too close are known to
    /// it. False as soon as one pair's are not, or one is in `unchecked`, and for a joint that
    /// turns, which is measured only at the positions tried, or where `sampling` tells of pairs left
    /// out that could matter: the sweep is then not shown to be clear, whatever the pairs say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub certain: Option<bool>,
    /// With `gap_tolerance`: the pairs that could not be measured at some position. They are not
    /// known to be clear.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unchecked: Option<Vec<UncheckedPair>>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One pair over the sweep.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SweepPair {
    /// The body of the moving occurrence.
    pub a: String,
    /// The other body.
    pub b: String,
    /// The least distance between them over the positions tried, in mm (0 when they overlap or
    /// touch); `null` when no position could be measured.
    pub min_clearance: Option<f64>,
    /// The first position tried, along the sweep, where `min_clearance` is reached. With
    /// `gap_tolerance` and `certain`, the one tried before it is at most `gap_tolerance` of travel
    /// away.
    pub at: Option<f64>,
    /// Where the two bodies are nearest at `at`: the point on `a`, in world coordinates (as
    /// `inspect.clearance`'s `near[].from`). Absent when they overlap there or it is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<[f64; 3]>,
    /// The point on `b` that is nearest to `from`, in world coordinates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<[f64; 3]>,
    /// The runs of consecutive tried positions where they overlap or are closer than `clearance`:
    /// `[first, last]` in sweep order.
    pub overlap_intervals: Vec<[f64; 2]>,
    /// Where they first touch: the first tried position in contact, refined by bisection with
    /// `contact_tolerance` (the middle of the last interval); `null` when they never touch. With
    /// `gap_tolerance` told as `too_close` is: a position where they may overlap or only touch is
    /// in contact.
    pub first_contact: Option<f64>,
    /// How many positions could not be measured for this pair.
    pub unchecked_steps: usize,
    /// With `gap_tolerance`: nowhere on the sweep are they closer than this, in mm. Within
    /// `gap_tolerance` of `min_clearance` when `certain`. The least gap lies between the two, or
    /// between this and `min_clearance_at_most` where that is given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_clearance_at_least: Option<f64>,
    /// With `gap_tolerance`, where `exact` is false: the least gap is no more than this, in mm.
    /// `min_clearance` is then the least distance of the triangles, and the faces may be farther
    /// apart, by as much as the triangles stand off them. Absent where every gap was measured on
    /// exact faces: `min_clearance` is then the most it can be.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_clearance_at_most: Option<f64>,
    /// With `gap_tolerance`: every stretch of the sweep where they overlap or are closer than
    /// `clearance`, `[first, last]` in sweep order. They overlap by however small a volume they
    /// share, unless each piece of the shared part is shown to be no thicker than how exactly the
    /// two bodies are known (some 0.00004 mm for two bodies made here): that is a touch. Each end is
    /// the clear position next to it, at most `gap_tolerance` of travel outside the true one. Two
    /// that are less than ten times `gap_tolerance` of travel apart may be given as one; where a
    /// longer free stretch between them is not ruled out, `certain` is false. One no longer than
    /// `gap_tolerance`, in which the gap goes below `clearance` by less than half of it, may be
    /// missing: `min_clearance_at_least` is then below `clearance`, or 0. Where `exact` is false,
    /// the stretches are those of the triangles: an end may be off by twice `gap_tolerance` either
    /// way, and a stretch of up to three times that length may be missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub too_close: Option<Vec<[f64; 2]>>,
    /// With `gap_tolerance`: whether the least gap, `at` and the stretches are known to it. False too
    /// where they may come free for ten times `gap_tolerance` or more within a stretch of
    /// `too_close`: a long one is looked at in a limited number of places. False as well where a gap
    /// measured on triangles stays so near `clearance`, for more than `gap_tolerance` of travel,
    /// that the faces may be closer than it or not. Without a `clearance` that is a touch, which
    /// triangles do not tell from a slight overlap. The same goes for two solids that share, for as
    /// long, a part that may be no thicker than how exactly they are known but is not shown to be.
    /// A pair in `unchecked` is never certain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub certain: Option<bool>,
    /// Why `certain` is false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uncertain: Option<String>,
    /// False for a pair with a mesh body: its gaps and overlaps were measured on triangles, the
    /// mesh body's own and, for a solid, ones made for this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exact: Option<bool>,
}

/// A pair that could not be measured everywhere. Two solids are measured on their exact faces:
/// a position where only their display triangles gave a distance counts as not measured. So does one
/// where a pair with a mesh body has more triangles than there is memory or time for.
#[derive(Debug, Serialize, JsonSchema)]
pub struct UncheckedPair {
    /// The body of the moving occurrence.
    pub a: String,
    /// The other body.
    pub b: String,
    /// What could not be measured.
    pub reason: String,
}
