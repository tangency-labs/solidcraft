//! Contract and reply type for Interference (`inspect.interference`, #12874), whose handler is
//! `interference` in `cmd/interference.rs`: the pairs of solid bodies that share volume, and how
//! much, in world placement. It changes nothing.
//!
//! Its hits and its `unchecked` entries have the shapes of Inspect Clearance's `Overlap` and
//! `Unchecked` (`schema/clearance.rs`), which it reuses. The handler reads its parameters from
//! the raw JSON, so each key here reads as its handler reads it and fails with its message.
//! Whether each body exists stays the handler's to check.

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::clearance::{AssumedThreadEngagement, Overlap, SkipWithin, ThreadEngagement, ThreadHandMismatch, Unchecked};
use super::config::NameList;
use super::motion::{PartPlace, PartRef};

/// The longest `budget_s` a call takes: a day (`MAX_BUDGET_S` in `cmd/interference.rs`).
const MAX_BUDGET_S: f64 = 86_400.0;

/// Find the pairs of solid bodies that share volume, in world placement, and how much. Pairs are
/// ruled out by their boxes and certified contact. The solid pairs left are intersected exactly,
/// slowest first, within `budget_s`. Mesh bodies aren't intersected: each is listed in
/// `unchecked`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct InterferenceParams {
    /// The bodies to check, by name. Default (or `null`): every body (but those in `against`,
    /// when it is given). A name that is no body is refused.
    #[serde(default)]
    pub bodies: Option<NameList>,
    /// Only pairs with one body in `bodies` and the other here, as in `inspect.clearance`. A
    /// name that is no body is refused. `"*"`: every body, so `bodies` are checked against the
    /// rest of the design (a step's delta hints this for the bodies it made or moved). Default
    /// (or `null`): every pair of `bodies`.
    #[serde(default)]
    pub against: Option<NameList>,
    /// Pairs not to check: of bodies of one occurrence (`occurrence`), or inside one placed
    /// component, its subcomponents included (`component`), as in `inspect.clearance`. Default
    /// (or `null`): every pair.
    #[serde(default)]
    pub skip_within: Option<SkipWithin>,
    /// The seconds the exact checks may take, above 0, at most 86400 (a day). Pairs not finished
    /// by then are listed in `unchecked`, and the call returns. Default (or `null`): 240.
    #[serde(default, deserialize_with = "budget_s")]
    #[schemars(schema_with = "budget_s_schema")]
    pub budget_s: Option<f64>,
    /// Pairs left out, such as a pin in its hole: `[a, b]`, each side a body's world name or an
    /// occurrence's id or name, matching every body under it. `[a, b, reason]` also declares the
    /// overlap intended for the rest of the session: later checks call it `intended: declared
    /// (reason)` and a step's `delta` leaves it out. Default: none.
    #[serde(default)]
    pub exclude_pairs: Option<Vec<ExcludedPair>>,
    /// Component envelopes (`solid.bounding_solid` with `component`) are left out unless named
    /// (the default, false); true checks each one instead of the bodies inside it, and a body
    /// named inside one means it. An envelope is never paired with a body inside it.
    #[serde(default, deserialize_with = "super::clearance::envelopes_key")]
    pub envelopes: Option<bool>,
    /// True leaves out of `interferences` a threaded part in a tapped hole of its own thread
    /// (same designation, same axis, threads overlapping along it): the screw of the library and
    /// its tapped hole share the thread's volume by design. They stay listed in
    /// `thread_engagements`. Default false: they are reported as any other pair.
    #[serde(default, deserialize_with = "super::clearance::ignore_thread_engagement_key")]
    pub ignore_thread_engagement: Option<bool>,
    /// True reads a threaded part of the library in a plain hole of another body as a thread
    /// engagement when a bore on the screw's axis, over its threaded stretch, is between the
    /// thread's minor diameter and its tap drill (0.1 mm over), no thread is declared on that axis
    /// in the body, and the volume the two share is no more than the thread's ring holds over the
    /// length bore and thread overlap: a tapped hole drawn as a drilled one. Such a pair is listed
    /// in `assumed_thread_engagements` (an assumption, to be checked) instead of `interferences`.
    /// A hole smaller than the minor diameter, or any volume the ring does not explain (a head
    /// sunk into the body, a hole too short), stays an interference. Default false: the reply is
    /// as without it.
    #[serde(default, deserialize_with = "super::clearance::thread_from_drill_key")]
    pub thread_from_drill: Option<bool>,
    /// List only the largest this many overlaps in `interferences`, by volume, largest first (0: none
    /// listed, for the totals alone). `count` still counts them all, and `total_volume_mm3` and
    /// `omitted` say what the list leaves out. Default (or `null`): all of them, as before.
    #[serde(default, deserialize_with = "list_limit")]
    #[schemars(with = "Option<u64>")]
    pub limit: Option<usize>,
}

/// `limit`: a whole number of 0 or more, or `null`, as the handler reads it (the check names the
/// key).
fn list_limit<'de, D: Deserializer<'de>>(d: D) -> Result<Option<usize>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        v => v.as_u64().and_then(|n| usize::try_from(n).ok()).map(Some).ok_or_else(|| D::Error::custom("must be a whole number of 0 or more")),
    }
}

/// `budget_s`: seconds above 0, at most a day, or `null`, as the handler reads it (with
/// `params::num`, which takes the number finite and smaller than 1e9 in size), with its message
/// (the check names the key).
fn budget_s<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        v => v
            .as_f64()
            .filter(|s| s.is_finite() && *s > 0.0 && *s <= MAX_BUDGET_S)
            .map(Some)
            .ok_or_else(|| D::Error::custom(format!("must be a number of seconds above 0, at most {MAX_BUDGET_S}"))),
    }
}

fn budget_s_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "The seconds the exact checks may take, above 0, at most 86400 (a day). Pairs not finished by then are listed \
            in `unchecked`, and the call returns. Default (or `null`): 240.",
        "type": ["number", "null"],
        "exclusiveMinimum": 0,
        "maximum": MAX_BUDGET_S,
    })
}

/// One of `exclude_pairs`: `[a, b]`, or `[a, b, reason]` for an overlap that is meant to be there.
#[derive(Debug)]
pub struct ExcludedPair;

impl<'de> Deserialize<'de> for ExcludedPair {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let message = "each of `exclude_pairs` is a pair, [a, b], or a pair and why it may overlap, [a, b, reason]";
        match Value::deserialize(d)? {
            Value::Array(items) => match items.as_slice() {
                [a, b] | [a, b, Value::String(_)] if items.get(2).is_none_or(|r| r.as_str().is_some_and(|r| !r.trim().is_empty())) => {
                    PartRef::deserialize(a.clone()).map_err(D::Error::custom)?;
                    PartRef::deserialize(b.clone()).map_err(D::Error::custom)?;
                    Ok(ExcludedPair)
                }
                _ => Err(D::Error::custom(message)),
            },
            _ => Err(D::Error::custom(message)),
        }
    }
}

impl JsonSchema for ExcludedPair {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "ExcludedPair".into()
    }
    fn json_schema(g: &mut SchemaGenerator) -> Schema {
        let side = g.subschema_for::<PartRef>();
        json_schema!({
            "description": "[a, b]: a pair left out; [a, b, reason]: an overlap declared intended, with why.",
            "type": "array",
            "prefixItems": [side.clone(), side, {"type": "string", "minLength": 1}],
            "minItems": 2,
            "maxItems": 3,
        })
    }
}

/// The time one pair's exact check took, in ms.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PairTime {
    pub a: String,
    pub b: String,
    pub ms: f64,
    /// The kernel's boolean time within it.
    pub boolean_ms: f64,
    /// The kernel's tessellation time within it.
    pub tessellate_ms: f64,
}

/// A pair that shares volume, and where each body sits in the assembly.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PlacedOverlap {
    #[serde(flatten)]
    pub overlap: Overlap,
    pub a_part: PartPlace,
    pub b_part: PartPlace,
    /// `unintended`, or `intended: ` and why: `declared (reason)` (`exclude_pairs` with a
    /// reason), `combined by <feature>` (a Combine takes both bodies), `thread engagement (M6)`,
    /// `cable branch junction (<parent> anchor <n>)` (a branched cable meeting its parent or
    /// sibling at their shared split anchor) or `cable through clip <name>` (a cable in the bore
    /// of a clip its own route is anchored to). An unintended overlap is a mistake to fix: move,
    /// resize or combine the bodies.
    pub intent: String,
}

/// A pair or mesh body not checked, and where each body sits in the assembly.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PlacedUnchecked {
    #[serde(flatten)]
    pub unchecked: Unchecked,
    pub a_part: PartPlace,
    /// `null` for a mesh body.
    pub b_part: Option<PartPlace>,
}

/// What `inspect.interference` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InterferenceResult {
    /// The pairs above the volume threshold, with the volume, its surface area, its box and its centre.
    pub interferences: Vec<PlacedOverlap>,
    /// How many. Check `pairs_below_threshold` and `unchecked` even when this is zero. All of them,
    /// whatever `limit` lists.
    pub count: usize,
    /// With `limit`: the volume all `count` overlaps share together (mm³). Absent without `limit`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_volume_mm3: Option<f64>,
    /// With `limit`: how many of the `count` overlaps `interferences` leaves out (the smaller
    /// ones). Absent without `limit`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omitted: Option<usize>,
    /// The pairs of `interferences` that are a threaded part in a tapped hole of its own thread.
    /// Absent when there are none; left out of `interferences` and `count` with
    /// `ignore_thread_engagement`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thread_engagements: Vec<ThreadEngagement>,
    /// With `thread_from_drill`: the pairs left out of `interferences` that are a threaded part in
    /// a plain hole at the tap-drill diameter of its thread, with no thread declared on the hole.
    /// Each says it is an assumption. Absent when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assumed_thread_engagements: Vec<AssumedThreadEngagement>,
    /// The pairs of `interferences` that are a threaded part on the axis of a tapped hole of its
    /// size but of the other hand: why they are no thread engagement. They stay in
    /// `interferences`. Absent when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thread_hand_mismatches: Vec<ThreadHandMismatch>,
    /// How many solid bodies were checked (with `against`: those of `bodies`).
    pub checked: usize,
    /// The pairs that couldn't be checked, with the reason (a boolean that failed, or the time
    /// budget ran out), and each mesh body (`b` is then `null`).
    pub unchecked: Vec<PlacedUnchecked>,
    /// Whether more than 20000 pairs had overlapping boxes, so `skipped_pairs` were left out.
    pub truncated: bool,
    pub skipped_pairs: usize,
    /// The pairs whose boxes overlap.
    pub pairs_candidate: usize,
    /// Of those, the pairs cleared by their exact boxes or exact contact test, without a boolean.
    pub pairs_cleared: usize,
    /// The pairs intersected exactly.
    pub pairs_intersected: usize,
    /// Pairs with a measured positive volume at or below 1e-9 × max(size, 1 mm)³, excluded from
    /// `count`. Size is the first body's bounding box diagonal. For envelopes the smaller size
    /// applies and such pairs are listed in `unchecked` instead.
    pub pairs_below_threshold: usize,
    /// The pairs not finished within the time budget.
    pub pairs_not_checked: usize,
    /// The pairs left out by `exclude_pairs`.
    pub pairs_excluded: usize,
    /// The time budget, in seconds.
    pub budget_s: f64,
    /// Whether it ran out.
    pub budget_exceeded: bool,
    /// The worker threads the exact checks ran on; 0: on the calling thread.
    pub threads: usize,
    /// The kernel's boolean and tessellation time, summed over the pairs, in ms.
    pub boolean_ms: f64,
    pub tessellate_ms: f64,
    /// The slowest pairs, at most 8, slowest first.
    pub slowest: Vec<PairTime>,
    /// The time the whole call took, in ms.
    pub ms: f64,
    /// Why nothing was compared, when the call's parameters make no pair of solid bodies (one body
    /// in `bodies` and no `against`, or nothing for `against`). Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
