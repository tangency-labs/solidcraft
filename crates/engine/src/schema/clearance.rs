//! Contract and result types for `inspect.clearance` in `cmd/clearance.rs` (#11051).

use std::borrow::Cow;
use std::collections::BTreeMap;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::check::whole;
use super::clash_review::{PairReview, ReviewSummary};
use super::types::StringList;
use crate::params;

/// Most neighbours a body's `nearest` list holds.
pub const MAX_NEAREST: usize = 1000;
/// Largest clearance (mm).
pub const MAX_CLEARANCE: f64 = 1e6;
/// Most pairs `pairs` lists.
pub const MAX_PAIR_LIST: usize = 100_000;

/// What `envelopes` says when it is neither true nor false, here and in `inspect.interference`.
pub(crate) const ENVELOPES_MESSAGE: &str = "`envelopes` must be true (check each component envelope instead of the bodies inside it) or false";

/// `envelopes`: true or false, `null` as left out, with the handlers' message for anything else.
pub(super) fn envelopes_key<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(b)),
        _ => Err(D::Error::custom(whole(ENVELOPES_MESSAGE))),
    }
}

/// What `ignore_thread_engagement` says when it is neither true nor false, here and in
/// `inspect.interference`.
pub(crate) const IGNORE_THREAD_ENGAGEMENT_MESSAGE: &str = "`ignore_thread_engagement` must be true or false";

/// `ignore_thread_engagement`: true or false, `null` as left out, with the handlers' message for
/// anything else.
pub(super) fn ignore_thread_engagement_key<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(b)),
        _ => Err(D::Error::custom(whole(IGNORE_THREAD_ENGAGEMENT_MESSAGE))),
    }
}

/// What `review` says when it is neither true nor false.
pub(crate) const REVIEW_MESSAGE: &str = "`review` must be true (compare with the last saved check) or false";

/// `review`: true or false, `null` as left out, with the handler's message for anything else.
fn review_key<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(b)),
        _ => Err(D::Error::custom(whole(REVIEW_MESSAGE))),
    }
}

/// Find the solid bodies that overlap, and those closer than `clearance`, in world placement.
/// Distances are measured on the exact faces and edges; the meshes only rule pairs out. Mesh
/// bodies aren't measured: each is listed in `unchecked`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ClearanceParams {
    /// The bodies to check (default: every solid body but those in `against`).
    #[serde(default)]
    pub bodies: Option<StringList>,
    /// Only pairs with one body in `bodies` and the other here.
    #[serde(default)]
    pub against: Option<StringList>,
    /// Smaller overlaps count as contact, in mm³ (default 0.01).
    #[serde(default, deserialize_with = "min_volume")]
    #[schemars(schema_with = "min_volume_schema")]
    pub min_volume: Option<f64>,
    /// Report pairs closer than this, in mm: 0 to 1 000 000 (default 0).
    #[serde(default, deserialize_with = "clearance")]
    #[schemars(schema_with = "clearance_schema")]
    pub clearance: Option<f64>,
    /// A gap below this is contact, 0, in mm: 0 to 1 (default 1e-6).
    #[serde(default, deserialize_with = "tolerance")]
    #[schemars(schema_with = "tolerance_schema")]
    pub tolerance: Option<f64>,
    /// Each body of `bodies` gets its this many nearest others, 0 to 1000 (default 0); a
    /// fraction is rounded down.
    #[serde(default, deserialize_with = "nearest")]
    #[schemars(schema_with = "nearest_schema")]
    pub nearest: Option<f64>,
    /// Exactly these pairs of bodies, each `[body_a, body_b]`, instead of every `bodies` ×
    /// `against` pair: not together with `bodies` or `against`. A body paired with itself is
    /// refused; a pair listed twice, or in both orders, is checked once.
    #[serde(default)]
    pub pairs: Option<PairList>,
    #[serde(default)]
    pub skip_within: Option<SkipWithin>,
    /// Component envelopes (`solid.bounding_solid` with `component`) are left out unless named
    /// (the default, false); true checks each one instead of the bodies inside it, and a body
    /// named inside one means it. An envelope is never paired with a body inside it.
    #[serde(default, deserialize_with = "envelopes_key")]
    pub envelopes: Option<bool>,
    /// True leaves out of `overlaps` and `near` a threaded part in a tapped hole of its own
    /// thread (same designation, same axis, threads overlapping along it): the screw of the
    /// library and its tapped hole share the thread's volume by design. They stay listed in
    /// `thread_engagements`. `nearest` is not filtered. Default false: they are reported as any
    /// other pair.
    #[serde(default, deserialize_with = "ignore_thread_engagement_key")]
    pub ignore_thread_engagement: Option<bool>,
    /// True says of each pair found what became of it since the last saved check
    /// (`assembly.clash_review.save_check`): new, changed, open, to fix or accepted, and lists the
    /// saved findings that are fixed or could not be checked. `clearance`, `min_volume`,
    /// `tolerance`, `skip_within`, `envelopes` and `ignore_thread_engagement` are then the saved
    /// check's where they are left out. Only reads. Default false.
    #[serde(default, deserialize_with = "review_key")]
    pub review: Option<bool>,
}

/// `pairs`: a list of `[body_a, body_b]`, each two body names, at most [`MAX_PAIR_LIST`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PairList(pub Vec<[String; 2]>);

impl<'de> Deserialize<'de> for PairList {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let fail = || D::Error::custom("must be a list of [body_a, body_b] pairs of body names");
        match Value::deserialize(d)? {
            Value::Array(a) if a.len() > MAX_PAIR_LIST => Err(D::Error::custom(format!("must have at most {MAX_PAIR_LIST} items"))),
            Value::Array(a) => a
                .into_iter()
                .map(|v| match v {
                    Value::Array(two) => match <[Value; 2]>::try_from(two) {
                        Ok([Value::String(x), Value::String(y)]) => Some([x, y]),
                        _ => None,
                    },
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()
                .map(PairList)
                .ok_or_else(fail),
            _ => Err(fail()),
        }
    }
}

impl JsonSchema for PairList {
    fn schema_name() -> Cow<'static, str> {
        "PairList".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Pairs of bodies: a list of [body_a, body_b].",
            "type": "array",
            "items": {"type": "array", "items": {"type": "string"}, "minItems": 2, "maxItems": 2},
            "maxItems": MAX_PAIR_LIST
        })
    }
}

/// What `key` says when it is not a number from 0 to `max`, here and in `inspect.clearance`.
/// `params::num` refuses a size of 1e9 or more, so a `max` at or past it is stated as that
/// limit, "below 1e9", not as the unreachable `max` itself.
pub(crate) fn up_to_message(key: &str, max: f64) -> String {
    if max >= 1e9 { format!("`{key}` must be a number from 0 to below 1e9") } else { format!("`{key}` must be a number from 0 to {max}") }
}

/// A number from 0 to `max`, read as the handler reads it (`params::num`: finite, under 1e9 in
/// size), with its message; `null` is the default.
macro_rules! up_to {
    ($read:ident, $schema:ident, $key:literal, $max:expr) => {
        pub(super) fn $read<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
            match Value::deserialize(d)? {
                Value::Null => Ok(None),
                v => v
                    .as_f64()
                    .and_then(params::finite)
                    .filter(|x| (0.0..=$max).contains(x))
                    .map(Some)
                    .ok_or_else(|| D::Error::custom(whole(up_to_message($key, $max)))),
            }
        }

        pub(super) fn $schema(_: &mut SchemaGenerator) -> Schema {
            json_schema!({"type": ["number", "null"], "minimum": 0, "maximum": f64::min($max, 1e9), "exclusiveMaximum": 1e9})
        }
    };
}

up_to!(min_volume, min_volume_schema, "min_volume", f64::MAX);
up_to!(clearance, clearance_schema, "clearance", MAX_CLEARANCE);
up_to!(tolerance, tolerance_schema, "tolerance", 1.0);
up_to!(nearest, nearest_schema, "nearest", MAX_NEAREST as f64);

/// Pairs not to check: of bodies of one occurrence (`occurrence`), or inside one placed
/// component, its subcomponents included (`component`). `null` checks every pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipWithin {
    Occurrence,
    Component,
}

impl<'de> Deserialize<'de> for SkipWithin {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)?.as_str() {
            Some("occurrence") => Ok(SkipWithin::Occurrence),
            Some("component") => Ok(SkipWithin::Component),
            _ => Err(D::Error::custom(whole("`skip_within` must be \"occurrence\", \"component\" or null"))),
        }
    }
}

impl JsonSchema for SkipWithin {
    fn schema_name() -> Cow<'static, str> {
        "SkipWithin".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Pairs not to check: of bodies of one occurrence (`occurrence`), or inside one placed component, its subcomponents included (`component`). null checks every pair.",
            "enum": ["occurrence", "component", null]
        })
    }
}

/// What `inspect.clearance` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Clearance {
    /// Pairs that share at least `min_volume`.
    pub overlaps: Vec<Reviewed<Overlap>>,
    /// Pairs closer than `clearance`, nearest first; a pair in contact is at 0.
    pub near: Vec<Reviewed<NearPair>>,
    /// The pairs that overlap or are closer than `clearance` but were declared intended, for the
    /// session (`inspect.interference`'s `exclude_pairs` with a reason) or saved in the design
    /// (`assembly.intended_contact.add`): left out of `overlaps` and `near`. Two cable bodies that
    /// meet at the split their routes share are listed here as well, and in `near` or `unchecked`
    /// too where they come near each other again away from it, or that cannot be told. Absent when
    /// there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub intended: Vec<Reviewed<IntendedPair>>,
    /// The pairs of `overlaps` and `near` that are a threaded part in a tapped hole of its own
    /// thread. Absent when there are none; left out of those two lists with
    /// `ignore_thread_engagement`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thread_engagements: Vec<ThreadEngagement>,
    /// The pairs of `overlaps` and `near` that are a threaded part on the axis of a tapped hole
    /// of its size but of the other hand: why they are no thread engagement. Absent when there
    /// are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thread_hand_mismatches: Vec<ThreadHandMismatch>,
    /// With `nearest`: each body of `bodies`, with its nearest others (pairs in `unchecked` are
    /// omitted).
    pub nearest: BTreeMap<String, Vec<Neighbour>>,
    /// Pairs whose overlap couldn't be worked out, and each mesh body, which isn't measured
    /// (`b` is then `null`).
    pub unchecked: Vec<Unchecked>,
    /// Number of entries in `unchecked`: non-zero means the check is incomplete, so empty
    /// `overlaps` must not be read as clean while this is greater than 0.
    pub unchecked_count: usize,
    /// How many solid bodies were checked.
    pub bodies: usize,
    pub pairs_checked: usize,
    /// Of those, the pairs measured by an earlier call: neither body changed or moved since.
    pub pairs_reused: usize,
    /// Pairs ruled out by their boxes.
    pub pairs_pruned: usize,
    /// The pairs tested: measured now or taken from an earlier call, as `pairs_checked`.
    pub pairs_tested: usize,
    /// Whether there were more pairs than one call measures.
    pub truncated: bool,
    /// How long it took (ms).
    pub ms: f64,
    /// How long it took (ms): the same as `ms`.
    pub elapsed_ms: f64,
    /// Why nothing was compared, when the call's parameters make no pair. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// With `review`: how the check compares with the last saved one. Absent without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<ReviewSummary>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A pair found, and with `review` what became of it since the last saved check.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Reviewed<T> {
    #[serde(flatten)]
    pub pair: T,
    /// With `review`: the pair's state. Absent without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<PairReview>,
}

impl<T> From<T> for Reviewed<T> {
    fn from(pair: T) -> Self {
        Reviewed { pair, review: None }
    }
}

/// A pair that overlaps or is too close, declared intended.
#[derive(Debug, Serialize, JsonSchema)]
pub struct IntendedPair {
    pub a: String,
    pub b: String,
    /// Why the two are meant to meet, as declared.
    pub reason: String,
    /// The volume they share, when they overlap (mm³).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_mm3: Option<f64>,
    /// How far apart they are, when they do not overlap (mm; 0 in contact).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance_mm: Option<f64>,
    /// The saved intended contact that covers the pair, its two sides as saved. To remove it,
    /// pass each side's value to `assembly.intended_contact.remove` as `a` and `b` (a body's
    /// name from `body` or `gone_body`, an occurrence's id from `occurrence`), not the object
    /// that holds it. Absent when the pair was declared for this session only
    /// (`inspect.interference`'s `exclude_pairs` with a reason), which is not saved; present
    /// beside `session` when the pair is both saved and declared for the session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved: Option<SavedContactSides>,
    /// True when the pair is declared for this session (`inspect.interference`'s
    /// `exclude_pairs` with a reason): that reason is the one shown, and removing the saved
    /// contact leaves the pair intended until the session ends. Absent otherwise.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub session: bool,
}

/// A saved intended contact's two sides as saved.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SavedContactSides {
    pub a: SavedContactSide,
    pub b: SavedContactSide,
}

/// One side of a saved intended contact: a body by name, an occurrence by id, or a body that is
/// gone by the name it had. `assembly.intended_contact.remove` takes the value, not this object.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SavedContactSide {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrence: Option<u64>,
    /// A body side whose body is gone (another body was later renamed to its name): it matches
    /// no body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gone_body: Option<String>,
}

impl SavedContactSides {
    pub fn of(c: &solidcraft_doc::motion::IntendedContact) -> Self {
        let side = |s: &solidcraft_doc::motion::ContactSide| match s {
            solidcraft_doc::motion::ContactSide::Body(n) => SavedContactSide { body: Some(n.clone()), occurrence: None, gone_body: None },
            solidcraft_doc::motion::ContactSide::Occurrence(id) => SavedContactSide { body: None, occurrence: Some(*id), gone_body: None },
            solidcraft_doc::motion::ContactSide::GoneBody(n) => SavedContactSide { body: None, occurrence: None, gone_body: Some(n.clone()) },
        };
        SavedContactSides { a: side(&c.a), b: side(&c.b) }
    }
}

/// A threaded part in a tapped hole of its own thread: the same designation, on the same axis.
/// Shared by `inspect.clearance` and `inspect.interference`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ThreadEngagement {
    /// The body with the external thread (the screw).
    pub a: String,
    /// The body with the internal thread (the tapped hole).
    pub b: String,
    /// The thread's designation, as the screw records it (`M6`).
    pub designation: String,
    /// How far the two threads overlap along their common axis (mm).
    pub engagement_length_mm: f64,
}

/// A threaded part in a plain hole no thread is declared on, read as tapped because the hole is
/// the tap-drill diameter of the screw's thread: a guess (`thread_from_drill`), not a thread
/// the design records. Shared with `inspect.interference`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AssumedThreadEngagement {
    /// The body with the external thread (the screw).
    pub a: String,
    /// The body with the plain hole.
    pub b: String,
    /// The thread the hole is taken to be tapped to: the screw's designation (`M6`).
    pub assumed_thread: String,
    /// The diameter of the hole as read from its cylindrical face (mm).
    pub hole_diameter_mm: f64,
    /// How far the bore and the screw's threaded stretch overlap along the axis (mm).
    pub engagement_length_mm: f64,
    /// The volume the two share (mm³): at most the thread's ring over `engagement_length_mm`.
    pub volume_mm3: f64,
    /// Says this is an assumption: no thread is declared on `b` here, and gives the hole read and
    /// the range of diameters the thread's drill allows.
    pub assumption: String,
}

/// What `thread_from_drill` says when it is neither true nor false.
pub(crate) const THREAD_FROM_DRILL_MESSAGE: &str = "`thread_from_drill` must be true or false";

/// `thread_from_drill`: true or false, `null` as left out.
pub(super) fn thread_from_drill_key<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(b)),
        _ => Err(D::Error::custom(whole(THREAD_FROM_DRILL_MESSAGE))),
    }
}

/// A threaded part on the axis of a tapped hole of its size and pitch but of the other hand,
/// such as a right-hand screw in a hole of a mirrored body (a body mirror makes a right-hand
/// thread left-hand). Still a collision: it stays in the findings, `ignore_thread_engagement`
/// or not. Shared by `inspect.clearance` and `inspect.interference`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ThreadHandMismatch {
    /// The body with the external thread (the screw).
    pub a: String,
    /// The body with the internal thread (the tapped hole).
    pub b: String,
    /// The thread's designation, as the screw records it (`M6`).
    pub designation: String,
    /// The screw's hand: `right`, `left` or `both`.
    pub screw_hand: String,
    /// The tapped hole's hand: `right`, `left` or `both`.
    pub hole_hand: String,
    /// How far the two threaded stretches overlap along their common axis (mm).
    pub overlap_length_mm: f64,
}

/// Two bodies that overlap.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Overlap {
    pub a: String,
    pub b: String,
    /// The volume they share (mm³).
    pub volume_mm3: f64,
    /// The area of the shared volume's surface (mm²).
    pub area_mm2: f64,
    pub bbox: OverlapBounds,
    pub center: [f64; 3],
}

/// A box, by its corners.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OverlapBounds {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

/// Two bodies closer than `clearance`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NearPair {
    pub a: String,
    pub b: String,
    pub distance_mm: f64,
    /// The nearest point on `a`.
    pub from: [f64; 3],
    /// The nearest point on `b`.
    pub to: [f64; 3],
    /// For a contact: the volume they share, below `min_volume` (mm³).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overlap_mm3: Option<f64>,
    /// `false` when measured on the meshes, or where the search for the nearest points ended while
    /// the gap was still closing; absent when measured on the exact faces and edges.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exact: Option<bool>,
}

/// One of a body's nearest others.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Neighbour {
    pub body: String,
    pub distance_mm: f64,
}

/// A pair, or a mesh body, that wasn't measured.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Unchecked {
    pub a: String,
    /// The other body; `null` for a mesh body.
    pub b: Option<String>,
    pub reason: String,
    /// Non-boolean minimum distance between the pair (mm), when overlap could not be worked out
    /// but the boundary distance was still computable; absent for mesh bodies or when distance
    /// could not be computed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distance_mm: Option<f64>,
    /// `false` when `distance_mm` was measured on the meshes, or where the search for the nearest
    /// points ended while the gap was still closing; absent when measured on the exact faces and
    /// edges or when `distance_mm` is absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exact: Option<bool>,
}
