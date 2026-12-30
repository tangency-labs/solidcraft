//! Contracts and reply types for Route Check in `cmd/route_check.rs` (part of #24253). A route is
//! the ordered anchors a cable, hose or wire runs between; the check reports what the motion asks
//! of it: the length the route needs at every pose, the turn at each anchor the route bends
//! through, the slack loop a fixed cut length leaves, and the tube around the route's clearance
//! to chosen parts.
//!
//! The anchors and the motion read as Motion Trace's point and motion, and whether an occurrence,
//! study or joint exists stays the handler's to check, as `motion_trace.rs` explains.

use std::collections::BTreeMap;

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::de::Error as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::harness::KeepoutZoneParam;
use super::motion::PartRef;
use super::motion::require;
use super::motion_play::{ContactStop, LoopStop};
use super::motion_trace::{TraceMotionParams, occurrence_schema, point_schema, some_occurrence, some_point};
use super::ports::{PortOrClipRef, clip_key, clip_schema, port_key, port_schema};
use super::routes::RouteBranchListed;
use super::types::present;

/// The most anchors a route lists, as `cmd/route_check.rs` checks.
pub const MAX_ANCHORS: usize = 64;

fn occurrence_and_point_required(schema: &mut Schema) {
    require(schema, "occurrence");
    require(schema, "point");
}

/// Where an anchor sits: a point on a part, or a saved port or clip, and never parts of two.
fn anchor_place(schema: &mut Schema) {
    let either = |a: &str, b: &str| json!({"anyOf": [{"required": [a]}, {"required": [b]}]});
    let (on_part, held) = (either("occurrence", "point"), either("port", "clip"));
    schema.insert(
        "oneOf".into(),
        json!([
            {"required": ["occurrence", "point"], "not": held},
            {"required": ["port"], "not": on_part},
            {"required": ["clip"], "not": on_part},
        ]),
    );
}

/// `route`: an id or a name, with the handler's message for anything else, `null` included.
pub(super) fn route_key<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    id_or_name(d, "route")
}

pub(super) fn id_or_name<'de, D: serde::Deserializer<'de>>(d: D, key: &str) -> Result<Option<Value>, D::Error> {
    match Value::deserialize(d)? {
        v @ (Value::Number(_) | Value::String(_)) => Ok(Some(v)),
        _ => Err(D::Error::custom(format!("`{key}` must be an id or a name"))),
    }
}

pub(super) fn route_schema(_: &mut SchemaGenerator) -> Schema {
    schemars::json_schema!({"description": "A saved route, by id (a number) or name.", "type": ["number", "string"]})
}

pub(super) fn anchor_occurrence_schema(generator: &mut SchemaGenerator) -> Schema {
    let mut schema = occurrence_schema(generator);
    schema.insert("description".into(), json!("An occurrence or component id or name (0 or \"root\": root), or the full occurrence path (up to 64 ids; [] is root). When saving an anchor, the reference must resolve to one placement; use an occurrence id or full path to resolve ambiguity. An ad-hoc check uses the first placement."));
    schema
}

/// One anchor of a route: a point on a part, as Motion Trace's `occurrence` and `point`, or a
/// saved connector `port` or routing `clip`, which the anchor then follows wherever it is moved.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = anchor_place)]
pub struct RouteAnchorParam {
    // `occurrence` and `point`, `port` and `clip` are optional in the type and required in the
    // schema, as Motion Trace's: left out, the handler refuses the call with its own message.
    #[serde(default, deserialize_with = "some_occurrence", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "anchor_occurrence_schema")]
    pub occurrence: Option<Value>,
    #[serde(default, deserialize_with = "some_point", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "point_schema")]
    pub point: Option<Value>,
    #[serde(default, deserialize_with = "port_key", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "port_schema")]
    pub port: Option<Value>,
    #[serde(default, deserialize_with = "clip_key", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "clip_schema")]
    pub clip: Option<Value>,
    /// The smallest bend radius this anchor's bend allows, in mm (above 0). A saved rounded
    /// corner needs its own radius. In an ad-hoc check, this defaults to the call's `radius`.
    #[serde(default)]
    pub radius: Option<f64>,
    /// Whether the cable may round past this corner at its radius, instead of passing through
    /// it. Only a corner between two spans can be rounded: the first and last anchors are the
    /// cable's ends. Default: the cable passes through.
    #[serde(default)]
    pub round: bool,
    /// The direction the cable must have at this anchor, travelling from the route's first
    /// anchor towards its last (a clip's or gland's axis), as a world direction where the
    /// anchor's point is read (`route.create` and `route.edit`: as shown; `route.check`: where
    /// the parts are placed, as Motion Trace reads the point); any length above 0. It turns
    /// with the part. Read only for a route with
    /// `lengths`. Default: the cable takes whatever direction bends it least; on a `port` that
    /// starts or ends the route, out of the port or into it (its `exit_dir`), and on a `clip`,
    /// along its axis, whichever way runs with the route.
    #[serde(default)]
    pub direction: Option<[f64; 3]>,
    /// Whether the cable slides through this anchor (a ring or guide) instead of being tied
    /// there, so length can move between the spans on either side. Only a corner between two
    /// spans can slide. Read only for a route with `lengths`. Default: tied, or on a `clip` as
    /// the clip's own `slides` says (which the anchor cannot contradict).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slides: Option<bool>,
    /// A flat cable's face normal at this anchor, as a world direction where the anchor's point
    /// is read, any length above 0 and not along the route there. It turns with the part. Read
    /// only on a saved route with a ribbon `section`: the ribbon's face looks this way here, and
    /// twists evenly to the next anchor that holds it. Default: held elsewhere (a rounded corner
    /// without one lies flat around its bend).
    #[serde(default)]
    pub normal: Option<[f64; 3]>,
}

/// A plane or cylinder the cable leans on, anchored to a part.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = wall_occurrence_and_plane)]
pub struct RouteWallParam {
    // `occurrence`, `point` and `normal` are optional in the type and required in the schema,
    // as an anchor's are: left out, the handler refuses the call with its own message.
    #[serde(default, deserialize_with = "some_occurrence", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "anchor_occurrence_schema")]
    pub occurrence: Option<Value>,
    #[serde(default, deserialize_with = "some_point", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "point_schema")]
    pub point: Option<Value>,
    /// A nonzero direction `[x, y, z]` read where `point` is. It points towards the cable's
    /// side of a plane or along a cylinder's axis.
    #[serde(default)]
    pub normal: Option<[f64; 3]>,
    /// A rounded wall: the cylinder of this radius (mm, above 0) about the axis `normal`
    /// through `point`, the cable outside it — the cylinder runs its whole axis, so keep the
    /// cable near the corner's plane. Without it the wall is a plane. At contact, the distance
    /// from the cylinder's axis to the cable's centreline is the sum of their radii.
    #[serde(default)]
    pub radius: Option<f64>,
}

/// A support face meeting a perpendicular face at a rounded edge. The guide extends
/// indefinitely along the edge (`along` × `normal`), not just across the part's width.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields, transform = guide_occurrence_and_pick)]
pub struct RouteGuideParam {
    // Required in the schema, optional here so the handler can explain missing inputs.
    #[serde(default, deserialize_with = "some_occurrence", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "occurrence_schema")]
    pub occurrence: Option<Value>,
    /// A world point in mm on the edge where the faces would meet before rounding.
    #[serde(default, deserialize_with = "some_point", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "point_schema")]
    pub point: Option<Value>,
    /// A nonzero world direction `[x, y, z]` in the support face, perpendicular to `normal`.
    /// Points across the edge from the support towards the far side, not along the edge.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "[f64; 3]")]
    pub along: Option<[f64; 3]>,
    /// The support face's outward normal towards the cable, a nonzero world direction `[x, y, z]`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "[f64; 3]")]
    pub normal: Option<[f64; 3]>,
    /// The guide's fillet radius in mm, not a minimum bend radius for the cable. At contact
    /// on the round, the centreline is this radius plus half the cable's `od` from its axis.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "guide_radius_schema")]
    pub radius: Option<f64>,
}

fn guide_radius_schema(_: &mut SchemaGenerator) -> Schema {
    schemars::json_schema!({"type": "number", "exclusiveMinimum": 0, "maximum": 1e6})
}

fn guide_occurrence_and_pick(schema: &mut Schema) {
    occurrence_and_point_required(schema);
    require(schema, "along");
    require(schema, "normal");
    require(schema, "radius");
}

fn wall_occurrence_and_plane(schema: &mut Schema) {
    require(schema, "occurrence");
    require(schema, "point");
    require(schema, "normal");
}

/// The motion inputs that cannot accompany a single sample in the current pose.
pub(crate) const MOTION_KEYS: [&str; 6] = ["study", "joint", "from", "to", "index", "samples"];

/// Check a cable, hose or wire route in its current pose or along a motion, without changing the design.
/// The route is either `anchors` given here, or a saved `route` by id or name — exactly one
/// of the two.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = route_and_sampling)]
pub struct RouteCheckParams {
    /// The route's anchors, in order along it: 2 to 64. Give these, or a saved `route` —
    /// not both, and not neither.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchors: Option<Vec<RouteAnchorParam>>,
    /// A saved route to check, by id or name. Give this, or `anchors` — not both, and not
    /// neither. With `against` or `solved_against`, the route's own outside diameter stands in
    /// when `od` is left out.
    #[serde(default, deserialize_with = "route_key", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "route_schema")]
    pub route: Option<Value>,
    /// The smallest bend radius every anchor without its own allows, in mm (above 0).
    #[serde(default)]
    pub radius: Option<f64>,
    /// The cable's outside diameter, in mm (above 0). A `wall` or `guide` holds the cable's
    /// centreline half this distance from its surface. Defaults to the saved route's diameter.
    #[serde(default)]
    pub od: Option<f64>,
    /// Check clearance against these parts and their descendants. Give `od` or use the saved
    /// route's outside diameter. Leave `against` out to skip clearance.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<PartRef>")]
    pub against: Option<Vec<PartRef>>,
    /// A wall the cable leans on: a plane through `point` with `normal` (any length above 0),
    /// or with `radius` a rounded one — a cylinder of that radius about the axis `normal`
    /// through `point`, the cable outside it. Both are read where the part `occurrence` places
    /// them and turn with it; the cable's own side of a plane is the one `normal` names. The
    /// wall can push, never pull, at a touch or along a stretch. A pose the solver cannot hold
    /// has no solved shape and does not count as clear. Needs the route's `lengths` and an `od`;
    /// the bends, self-contact and `solved_against` all read the leaned shape.
    #[serde(default)]
    pub wall: Option<RouteWallParam>,
    /// A support with a rounded right-angle corner, infinite along the edge. It moves with
    /// `occurrence` for this check only: it changes neither the saved route nor its Cable body.
    /// The bends, self-contact and `solved_against` read the shape solved against the guide;
    /// `shape.wall` reports contact or failure. Needs `lengths` and an `od`. Not with `wall`.
    #[serde(default)]
    pub guide: Option<RouteGuideParam>,
    /// Check the solved cable's body for overlap against these parts and their descendants, at
    /// each pose the motion reaches: the same shape `shape` reports, swept into a solid. Needs
    /// the route's `lengths` and an `od`, and cannot be given with `against` (call twice to
    /// compare the sketch clearance with the solved cable's overlap). Poses the motion never
    /// reached, shapes that did not solve and bodies that did not build are reported as not
    /// checked, never as clear. Every body under the parts listed is checked, up to 256 bodies
    /// in all; a body whose exact box stays apart from the cable's at a pose is cleared without
    /// a kernel query. Leave `solved_against` out to skip the check.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<PartRef>")]
    pub solved_against: Option<Vec<PartRef>>,
    /// The length the cable is cut to, in mm (above 0). Reports spare length and the deepest
    /// slack loop relative to the anchor polyline. Does not set the solver's `lengths`.
    #[serde(default)]
    pub cut_length: Option<f64>,
    /// With `against`: seconds the clearance check runs for, at most a day. Past them it stops with
    /// what it found, and the reply says where. Default: a work budget.
    #[serde(default)]
    pub budget_s: Option<f64>,
    /// With `anchors`: the cable's length on each span, in mm (one a span, each at least its
    /// anchors' distance at every pose). With it, the check solves the shape a cable of those
    /// lengths takes at every pose and reports its bends (`shape`). A saved route uses its own.
    #[serde(default)]
    pub lengths: Option<Vec<f64>>,
    /// Take one sample where the parts are placed, ignoring uncaptured moves and exploded views.
    /// Leave out `study`, `joint`, `from`, `to`, `index` and `samples`. Otherwise give a study
    /// or a joint with both endpoints.
    #[serde(default)]
    pub current_pose: bool,
    /// Run full wire-harness DRC (interval-certified bend radius, EMI power/signal separation,
    /// terminal plating parity, ampacity/overcurrent, strain relief, ring-lug pad tangency,
    /// clip fill/crowding, keepouts/envelope, and optional exact B-Rep clearance). Pass `{}` for
    /// defaults or set individual options.
    #[serde(default)]
    pub drc: Option<RouteDrcParams>,
    #[serde(flatten)]
    pub motion: TraceMotionParams,
}

/// Options for full wire-harness DRC inside `route.check`.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RouteDrcParams {
    /// Run exact solidcore B-Rep clearance/interference checks on built `CableBody` solids
    /// against chassis and foreign cables (filtering intended split junctions, clip bores, and
    /// intra-bundle conductors). Default: `false`.
    #[serde(default)]
    pub check_clearance: bool,
    /// Minimum required B-Rep clearance in mm when `check_clearance` is true (default: `0.0`).
    #[serde(default)]
    pub clearance_mm: Option<f64>,
    /// Check all saved routes in the design as one harness (default: `true` for DRC).
    #[serde(default)]
    pub whole_harness: Option<bool>,
    /// Keepout boxes in world mm that bundles must not enter.
    #[serde(default)]
    pub keepout_zones: Vec<KeepoutZoneParam>,
    /// Optional keep-inside bounding envelope in world mm.
    #[serde(default)]
    pub keep_inside_bounds: Option<KeepoutZoneParam>,
    /// Continuous wire currents by wire ID (`"cable:index"`) in amperes for ampacity checks.
    #[serde(default)]
    pub loads_a: BTreeMap<String, f64>,
    /// Minimum EMI gap between power and signal bundles in mm (default: `10.0`).
    #[serde(default)]
    pub min_emi_gap_mm: Option<f64>,
    /// Maximum unsupported run between clips in mm (default: `150.0`).
    #[serde(default)]
    pub max_unsupported_mm: Option<f64>,
    /// Rule identifiers to skip (e.g. `["unsupported_span"]`).
    #[serde(default)]
    pub skip: Vec<String>,
}

/// One design-rule finding emitted by `route.check` (`drc`).
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteDrcFinding {
    pub rule: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub advisory: bool,
    pub items: Vec<String>,
    pub measured: f64,
    pub limit: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
    pub message: String,
}

/// One exact B-Rep clearance/interference hit emitted by `route.check` (`drc.check_clearance`).
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteDrcClearanceHit {
    pub sample: usize,
    pub cable_body: String,
    pub other_body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_mm3: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance_mm: Option<f64>,
    pub message: String,
}

/// Something the harness checks were asked about and could not check.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteDrcUnchecked {
    /// The route or cable body.
    pub item: String,
    /// The body it could not be checked against.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other: Option<String>,
    pub reason: String,
}

/// Full wire-harness DRC report returned in `RouteChecked::drc`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteDrcReport {
    /// True where everything was checked, with no finding but advisory ones and no clearance hit.
    pub ok: bool,
    pub findings: Vec<RouteDrcFinding>,
    pub counts: BTreeMap<String, usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clearance_hits: Vec<RouteDrcClearanceHit>,
    /// What could not be checked: a route that cannot be laid or has no cable body, a mesh or
    /// surface beside a cable. `ok` is false while there is any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unchecked: Vec<RouteDrcUnchecked>,
    pub poses_checked: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_delta_l_pct: Option<f64>,
}

fn route_and_sampling(schema: &mut Schema) {
    // A null optional support counts as omitted, just as it does in the handler.
    schema.insert("not".into(), json!({"required": ["wall", "guide"], "properties": {"wall": {"type": "object"}, "guide": {"type": "object"}}}));
    // `anchors: null` is treated as omitted for compatibility with existing callers.
    schema.insert(
        "oneOf".into(),
        json!([
            {"required": ["anchors"], "properties": {"anchors": {"type": "array"}}},
            {"required": ["route"]}
        ]),
    );
    let motion = MOTION_KEYS.map(|key| json!({"required": [key]}));
    schema.insert(
        "anyOf".into(),
        json!([
            {"required": ["current_pose"], "properties": {"current_pose": {"enum": [true]}}, "not": {"anyOf": motion}},
            {"required": ["study"], "properties": {"current_pose": {"enum": [false]}}, "not": {"required": ["joint"]}},
            {"required": ["joint", "from", "to"], "properties": {"current_pose": {"enum": [false]}}, "not": {"required": ["study"]}}
        ]),
    );
}

/// The route's length over the motion.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteLength {
    /// The smallest length the route needs, in mm.
    pub min_mm: f64,
    /// The largest length the route needs, in mm.
    pub max_mm: f64,
    /// How much the needed length changes over the motion, in mm: max − min, what every cycle
    /// flexes the cable by.
    pub swing_mm: f64,
}

/// A pose of the motion, by its sample, with the route's length there.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RoutePose {
    /// The sample, 0 first.
    pub sample: usize,
    /// The route's length there, in mm.
    pub length_mm: f64,
}

/// The turn at one anchor the route bends through.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteTurn {
    /// The anchor, by its place in `anchors` (0 first).
    pub anchor: usize,
    /// The largest turn the route makes at the anchor over the motion, in degrees: the change of
    /// travel direction, 0 for a route that runs straight through, 180 for one that folds back.
    pub max_deg: f64,
    /// The sample where that largest turn is.
    pub at_sample: usize,
    /// The bend radius the anchor allows, in mm, or `null`: none was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radius_mm: Option<f64>,
    /// The length of the bend's arc at `radius_mm`, in mm, or `null` with it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arc_mm: Option<f64>,
    /// The bend's sagitta: how far the arc dips from the chord joining its ends, in mm — how
    /// much the bend cuts inside the polyline corner — or `null` with it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bulge_mm: Option<f64>,
    /// Present, and `true`, when `radius_mm` is less than half the cable's outside diameter (the
    /// call's `od` or the saved route's own): the cable cannot bend that tight without folding its
    /// inner side on itself (#32658).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub folds: bool,
}

/// The deepest slack loop the spare length of a `cut_length` cable can form.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteSlackLoop {
    /// The span the loop is deepest on: the anchors `span` and `span` + 1.
    pub span: usize,
    /// The pose the loop is deepest at.
    pub at_sample: usize,
    /// How far the loop reaches from the span's line, in mm.
    pub depth_mm: f64,
}

/// The corners `round` marks, at every pose the motion reached: whether their tangent arcs
/// fit on the spans, and the centreline length with them rounded. The samples cover the
/// poses the motion reached: one that stopped short ends at the pose where it stopped, which
/// is not necessarily the pose asked for.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteRounded {
    /// The anchors marked `round`, by their place in `anchors`.
    pub corners: Vec<usize>,
    /// One entry per pose the motion reached, in order.
    pub samples: Vec<RouteRoundedSample>,
    /// The rounded length's envelope, present only when the arcs fit at every pose reached.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length: Option<RouteLength>,
}

/// One pose's rounding of the corners `round` marks.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum RouteRoundedSample {
    /// The arcs fit. `length_mm` is the centreline length with the corners rounded, at the
    /// radii given: not the cable's required cut length, and not a promise that the whole
    /// cable meets its bend limit where a corner is left unrounded.
    Fits {
        /// The pose, as `lengths_mm` numbers them.
        sample: usize,
        /// The centreline length with the rounded corners, in mm.
        length_mm: f64,
    },
    /// The arcs fit, but a rounded corner's radius is less than half the cable's outside
    /// diameter (the call's `od` or the saved route's own): the cable cannot bend that tight
    /// without folding its inner side on itself, so the pose has no length (#32658).
    Folds {
        sample: usize,
        /// The corner, by its place in `anchors`.
        corner: usize,
        /// The corner's radius, in mm.
        radius_mm: f64,
        /// Half the cable's outside diameter: the least radius it bends to, in mm.
        min_radius_mm: f64,
    },
    /// A span is short of the straight the arcs take from its two ends.
    ShortSpan {
        sample: usize,
        /// The span: the anchors `span` and `span` + 1.
        span: usize,
        /// How much the span is short, in mm.
        deficit_mm: f64,
    },
    /// A corner cannot be rounded at all.
    UnroundedCorner {
        sample: usize,
        /// The anchor, by its place in `anchors`.
        corner: usize,
        reason: RouteUnrounded,
    },
    /// The numbers cannot settle a span: its straight is within their tolerance of what the
    /// arcs need, so the arcs may just fit, or be short by less than that.
    UnresolvedSpan {
        sample: usize,
        /// The span: the anchors `span` and `span` + 1.
        span: usize,
        /// How close the span's straight is to what the arcs need, at most: the tolerance
        /// the numbers settle the span at — the lengths' rounding, plus the arcs' own
        /// error where a turn near a fold-back magnifies it — in mm.
        within_mm: f64,
    },
    /// The numbers cannot settle a corner's turn.
    UnresolvedCorner {
        sample: usize,
        /// The anchor, by its place in `anchors`.
        corner: usize,
        reason: RouteUnresolved,
    },
}

/// Why a corner cannot be rounded.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RouteUnrounded {
    /// The route folds straight back at the anchor: no arc rounds a reversal.
    FoldBack,
    /// The anchor sits on its neighbour: there is no span to round.
    Coincident,
}

/// Why a corner's turn cannot be settled.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RouteUnresolved {
    /// The turn is too close to a fold-back for the numbers to read.
    Reversal,
    /// The anchors are too close, at the pose's size, to tell a short span from none.
    Coincident,
}

/// Sampled clearance between the straight-span tube and the chosen parts. With `against`
/// given the report is always present. Without a measurement it omits the gap, pose, part and point.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteClearance {
    /// The smallest sampled surface gap in mm, less the tube and part chord tolerances and
    /// clamped to zero. A positive gap does not rule out a clash between samples, at a rounded
    /// bend or slack loop, or when one closed surface lies entirely inside the other.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_mm: Option<f64>,
    /// The pose of the smallest gap.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_sample: Option<usize>,
    /// The part the tube came nearest to, by name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    /// The nearest point on that part, world, in mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
    /// The first sample skipped due to the work or time budget, if the budget ran out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped_at: Option<usize>,
}

/// A route's anchor on a saved port or clip, and whether the cable goes in.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteAnchorOn {
    /// The anchor's place in the route's list (0 first).
    pub anchor: usize,
    /// The port it sits on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<PortOrClipRef>,
    /// The clip it runs through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<PortOrClipRef>,
    /// The thickest cable it takes, in mm: the clip's bore, or the `max_wire_od_mm` of a port of
    /// one pin. Left out for a port of more (a cable carries several wires to it), or one that
    /// states none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub takes_od_mm: Option<f64>,
    /// How much thicker than that the cable is (`od`: the call's, or the saved route's own), in
    /// mm. Left out when it goes in, or no size is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub too_thick_mm: Option<f64>,
}

/// What `route.check` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteChecked {
    /// How many anchors the route lists.
    pub anchors: usize,
    /// How many samples were taken. One for `current_pose`, at sample 0.
    pub samples: usize,
    /// The straight polyline's length through the anchors at every sample, in mm: the anchors'
    /// reach, not the cable along its bends (`routed_mm` is that). `length`, `worst`,
    /// `shortest`, `excess_mm` and `slack_loop` read it.
    pub lengths_mm: Vec<f64>,
    /// The cable's length along the path the route lays at every sample, in mm, bends included:
    /// with lengths, the shape solved at the pose (`null` where it did not solve); with corners
    /// marked `round`, the centreline with them rounded (`null` where the arcs do not fit); with
    /// neither, the polyline, which is then the route's own path.
    pub routed_mm: Vec<Option<f64>>,
    /// The route's length envelope over the motion.
    pub length: RouteLength,
    /// The pose where the route is longest.
    pub worst: RoutePose,
    /// The pose where the route is shortest.
    pub shortest: RoutePose,
    /// The turn at each anchor the route bends through: every anchor but the first and last.
    pub turns: Vec<RouteTurn>,
    /// The sample where the motion stopped short, or `null`: the check ends there.
    pub stopped_at: Option<usize>,
    /// Where a loop stopped the joints, or `null`.
    pub stopped_by_loop: Option<LoopStop>,
    /// Where contact stopped the joints, or `null`.
    pub stopped_by_contact: Option<ContactStop>,
    /// The anchors that sit on a saved port or clip. Left out when none does.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports_and_clips: Vec<RouteAnchorOn>,
    /// With `cut_length`: the cut minus the anchor polyline length in mm. A positive value
    /// does not mean the cable can reach around a guide: see `shape.samples`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub excess_mm: Option<Vec<f64>>,
    /// With `cut_length`: the deepest slack loop any span forms at any pose, every span checked
    /// as if it held all the spare length (the worst case), or `null`: no spare length anywhere.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slack_loop: Option<RouteSlackLoop>,
    /// With a `round` anchor: the corners it marks, at every pose the motion reached —
    /// whether their arcs fit on the spans, and the centreline length with them rounded. The
    /// polyline report above is unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rounded: Option<RouteRounded>,
    /// With `against`: the tube's clearance to the parts listed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clearance: Option<RouteClearance>,
    /// With lengths (the call's or the saved route's): the shape the cable takes at every pose
    /// — the curve of least bending through the anchors that holds the lengths — and its bends.
    /// With a `wall` or `guide`, `shape.wall` says what the cable did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shape: Option<RouteShape>,
    /// With `solved_against`: the solved cable's body against the parts listed, at every pose
    /// the motion reached. Poses not reached, shapes not solved and bodies not built are
    /// reported as not checked, never as clear.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub solved_interference: Option<RouteSolvedInterference>,
    /// With a saved route whose `section` is a ribbon: how the flat cable lies along the route
    /// as laid along its anchors at every pose the motion reached: each rounded corner's bend
    /// (edgewise or over its face) and the twist between the anchors that hold its face.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ribbon: Option<RouteRibbon>,
    /// With a saved route that branches from a parent route or has child branches: the breakout
    /// tree relationship, trunk prefix and end-to-end conductor lengths at every reached pose,
    /// and (for a trunk or intermediate branch) the subtree harness summary without
    /// double-counting shared trunks. Omitted on standalone routes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<RouteBranchCheck>,
    /// With `drc`: full wire-harness design-rule report (bend radius, EMI, plating parity,
    /// ampacity, strain relief, ring-lug tangency, clip fill/crowding, keepouts, exact B-Rep
    /// clearance and multi-pose ΔL). Omitted unless `drc` is requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drc: Option<RouteDrcReport>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Breakout / harness tree relationship and cutting lengths for a saved route that branches from
/// another route or has child branches leaving it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteBranchCheck {
    /// The parent route and split anchor this branch starts from, when it is a branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<RouteBranchListed>,
    /// Direct child branches leaving this route, when any do.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub branches: Vec<RouteBranchListed>,
    /// At each reached pose, the trunk/ancestor prefix length from the harness root up to this
    /// branch's split anchor, in mm (`null` where an ancestor could not be laid). Omitted when
    /// this route has no parent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trunk_prefix_mm: Option<Vec<Option<f64>>>,
    /// At each reached pose, the end-to-end conductor length from the harness root to this
    /// branch's end (`trunk_prefix_mm + routed_mm`), in mm (`null` where either could not be
    /// laid). Omitted when this route has no parent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conductor_mm: Option<Vec<Option<f64>>>,
    /// Envelope of `conductor_mm` over the reached poses when every pose laid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conductor_length: Option<RouteLength>,
    /// Harness subtree summary when this route has child branches: total physical segment length
    /// without double-counting shared trunks, plus per-segment and end-to-end conductor lengths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<RouteHarnessSummary>,
}

/// Summary of the harness subtree rooted at the checked route (this route plus every descendant
/// branch), counting each physical segment once and reporting end-to-end conductor paths.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteHarnessSummary {
    /// Total physical segment length of this route plus all descendant branches at each reached
    /// pose, in mm (each segment counted once, never double-counting shared trunks; `null` where
    /// any segment could not be laid).
    pub total_segment_mm: Vec<Option<f64>>,
    /// Envelope of `total_segment_mm` over the reached poses when every pose laid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_segment_length: Option<RouteLength>,
    /// Every segment in this subtree (this route first, followed by descendant branches), with
    /// its own segment length and end-to-end conductor length from the harness root.
    pub segments: Vec<RouteHarnessSegment>,
}

/// One segment of a harness subtree summary in `route.check`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteHarnessSegment {
    /// The route's id.
    pub route: u64,
    /// The route's name.
    pub name: String,
    /// Parent route and split anchor. Omitted for a root trunk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<RouteBranchListed>,
    /// Whether this segment has no child branches (a terminal breakout where a conductor ends).
    pub leaf: bool,
    /// This segment's own routed length at every reached pose, in mm (`null` where it could not be
    /// laid, or its set lengths do not reach its anchors).
    pub segment_mm: Vec<Option<f64>>,
    /// End-to-end conductor length from the harness root to this segment's end at every reached
    /// pose, in mm.
    pub conductor_mm: Vec<Option<f64>>,
}

/// A flat cable along its route over the motion. Its face is held at the anchors with a
/// `normal`, and at each rounded corner along the whole bend (flat around it without a normal);
/// between those it twists evenly, the shorter way round.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteRibbon {
    /// The ribbon's width, mm.
    pub width_mm: f64,
    /// The ribbon's thickness, mm.
    pub thickness_mm: f64,
    /// Each rounded corner's bend, at the pose it leans most from a flat bend.
    pub bends: Vec<RouteRibbonBend>,
    /// The twist between each two neighbouring anchors that hold the face, at the pose it
    /// twists fastest.
    pub twists: Vec<RouteRibbonTwist>,
    /// Whether any corner bends the ribbon edgewise at any pose laid.
    pub edgewise: bool,
    /// The fastest twist anywhere at any pose laid, degrees a mm, or `null`: no pose was laid.
    pub max_deg_per_mm: Option<f64>,
    /// The poses where the ribbon could not be laid, with why: not checked, never clear.
    pub unlaid: Vec<RouteRibbonUnlaid>,
}

/// How one rounded corner bends a flat cable.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteRibbonBend {
    /// The corner's anchor (0 first).
    pub anchor: usize,
    /// The bend's radius, mm.
    pub radius_mm: f64,
    /// How far the ribbon's face leans from a flat bend, degrees: 0 bends it over its face (about
    /// its width), 90 wholly in its own plane.
    pub edgewise_deg: f64,
    /// Whether the bend is edgewise: the face leans more than 1 degree from a flat bend, which a
    /// flat cable takes only by creasing.
    pub edgewise: bool,
    /// Whether the radius is under half the ribbon's thickness, which folds it.
    pub folds: bool,
    /// The pose where it leans most.
    pub at_sample: usize,
}

/// A flat cable's twist between two anchors that hold its face.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteRibbonTwist {
    /// The anchor it twists from (0 first).
    pub from_anchor: usize,
    /// The anchor it twists to.
    pub to_anchor: usize,
    /// The twist, degrees, right hand about the direction of travel (from the first anchor to the
    /// last), in (-180, 180].
    pub twist_deg: f64,
    /// The ribbon's length between them, mm.
    pub length_mm: f64,
    /// The twist over that length, degrees a mm, unsigned.
    pub deg_per_mm: f64,
    /// The pose where it twists fastest.
    pub at_sample: usize,
}

/// A pose where a flat cable could not be laid along its route.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteRibbonUnlaid {
    /// The pose.
    pub sample: usize,
    /// Why.
    pub reason: String,
}

/// The shape a cable of set lengths takes along the motion: the curve of least bending through
/// the anchors, holding each tied span's length (across a sliding anchor, only the sum), and
/// leaving an anchor along its direction where it has one. Each pose is solved from the one
/// before, so a loop stays on its side.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteShape {
    /// Every pose the motion reached.
    pub samples: Vec<RouteShapeSample>,
    /// The tightest bend over the poses solved, or `null`: none of them bends the cable. Poses
    /// not solved (too short, straightened, unsettled) are in `samples` only: read them there
    /// before taking `null` for a straight cable.
    pub tightest: Option<RouteBend>,
    /// The largest displacement over all solved poses. The check measures from each node of
    /// the accepted installation to the nearest point on each solved pose's polyline. It does
    /// not check the reverse direction, so it can miss a detour between nodes. Omitted if the
    /// accepted installation is missing or unreadable, or if no pose solved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub displacement: Option<RouteDisplacement>,
    /// With `radius`: how many poses bend the cable tighter than it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub poses_below_radius: Option<usize>,
    /// With an outside diameter (the call's `od` or the saved route's): the nearest the cable
    /// comes to itself, where two parts of it more than two diameters apart along it lie nearer
    /// than the diameter, or `null`: nowhere on the poses solved (`samples` lists the others).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub self_contact: Option<Option<RouteSelfContact>>,
    /// With a saved route: whether the chain followed the installation the user accepted
    /// (`route.accept`). `true`: the first pose was seeded from it; `false`: the route holds an
    /// acceptance but it could not seed (its saved centreline does not read back — re-accept
    /// it), so the solve started cold. Omitted when there is no accepted installation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub followed_accepted: Option<bool>,
    /// With a `wall` or `guide`: what the cable did at every pose the motion reached.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wall: Option<Vec<RouteWallSample>>,
}

/// One pose's support, when `route.check` was given a `wall` or `guide`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum RouteWallSample {
    /// The cable stands clear of the wall: nothing to lean on.
    Free { sample: usize },
    /// The cable leans on the wall: the stretch it rests on, in world mm at that pose — from
    /// where the cable first takes the wall to where it leaves it, the cable's centreline, a
    /// cable radius off the wall's own surface. A touch is a stretch whose ends meet.
    /// `bend_mm` gives the tightest bend radius along the stretch, including its ends.
    /// Omitted when the cable is straight there. One contact is reported — the loaded one
    /// when the solve holds the wall, else the longest landing: the cable can also touch
    /// elsewhere without a reaction.
    Contact {
        sample: usize,
        /// The touch itself, or the point halfway along the cable's contact with the wall.
        at: [f64; 3],
        from: [f64; 3],
        to: [f64; 3],
        #[serde(skip_serializing_if = "Option::is_none")]
        bend_mm: Option<f64>,
    },
    /// The support cannot be held as asked: the reason. A proven guide shortfall also
    /// reports `too_short` with `deficit_mm` in `shape.samples`. There is no solved shape.
    Unsupported { sample: usize, reason: String },
    /// The pose's shape itself did not solve (too short, unsettled, straightened): read it in
    /// `shape.samples`.
    NotSolved { sample: usize },
}

/// One pose's shape.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum RouteShapeSample {
    /// Solved: the tightest bend's radius, in mm (`null`: straight).
    Solved { sample: usize, tightest_mm: Option<f64> },
    /// A span (or a run joined by sliding anchors, `first` to `last`) falls short of
    /// reaching its anchors or wrapping the guide by `deficit_mm`.
    TooShort { sample: usize, first: usize, last: usize, deficit_mm: f64 },
    /// The solve did not settle; `residual_mm` is how far a span's end still missed its anchor.
    Unsettled { sample: usize, residual_mm: f64 },
    /// Span `span` is pulled straight, so the cable cannot leave anchor `anchor` along that
    /// anchor's direction: it needs more length to turn there.
    Straightened { sample: usize, span: usize, anchor: usize },
    /// The wall the cable would lean on cannot be held as asked: the reason. The pose has no
    /// solved shape — the wall block says the same.
    WallRefused { sample: usize, reason: String },
}

/// A bend of the solved cable.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteBend {
    pub sample: usize,
    /// The span it is on (between anchors `span` and `span` + 1).
    pub span: usize,
    /// The bend's radius, in mm.
    pub radius_mm: f64,
    /// Where on the cable, as a world point at that pose.
    pub at: [f64; 3],
}

/// The cable's displacement from its accepted installation at one solved pose.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteDisplacement {
    /// The first sample where the displacement reaches its maximum.
    pub sample: usize,
    /// The largest distance in mm from an accepted node to its nearest point on the pose's polyline.
    pub max_mm: f64,
}

/// Where the cable comes nearest itself.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteSelfContact {
    pub sample: usize,
    /// Centreline to centreline, in mm.
    pub distance_mm: f64,
    /// Midway between the two nearest points, as a world point at that pose.
    pub at: [f64; 3],
}

/// One driven joint's values at a pose, as the motion asked for them and as it reached them.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct RouteJointValues {
    /// The joint's id.
    pub joint: u64,
    /// Its values, one a degree of freedom.
    pub values: Vec<f64>,
}

/// What the solved cable's body comes to against one checked part at one pose.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteSolvedVerdict {
    /// The part's occurrence, by name.
    pub part: String,
    /// The body on that part.
    pub body: String,
    pub result: RouteOverlap,
    /// Why the pair was left without a verdict, when it was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The volume the two bodies share, in mm³, when one was measured: an overlap, or the
    /// sliver an `uncertain` verdict names.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume_mm3: Option<f64>,
}

/// What the solved cable's body and a part's body come to at one pose. `no_overlap` is the
/// bodies' interiors certified apart (pure contact counts: it says nothing about a positive
/// gap); `overlap` is a shared volume above the app's noise floor, as `inspect.interference`
/// takes it; `uncertain` is a pair the kernel could not decide, or a shared volume under that
/// noise floor — real, but too small to count, and not a certified separation; `unchecked` is
/// a pair the check did not reach (a body that did not build, or its work or time budget ran
/// out).
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RouteOverlap {
    Overlap,
    NoOverlap,
    Uncertain,
    Unchecked,
}

/// The solved cable's check at one pose the motion reached.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteSolvedSample {
    pub sample: usize,
    /// The joint values the pose asked for.
    pub requested: Vec<RouteJointValues>,
    /// The joint values the pose reached: a pose the motion stopped short of holds at its stop,
    /// and the cable is read there.
    pub reached: Vec<RouteJointValues>,
    /// Why no cable body stands at this pose, or `null`: one was built and checked. The shape
    /// that did not solve is also in `shape.samples`; the reason here stands on its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unbuilt: Option<String>,
    /// One entry a checked part, in the order `solved_against` lists them. Empty when `unbuilt`
    /// says why no body stands.
    pub parts: Vec<RouteSolvedVerdict>,
}

/// With `solved_against`: the solved cable's body against the parts listed, at every pose the
/// motion reached — the same shape `shape` reports, swept into a solid. The body is swept along
/// arcs fitted to that solved centreline, as the Cable feature's body is, so the bend report's
/// radii and this body's surface come from one solved shape, at the fit's own precision. The
/// sketch tube's `clearance` answers a different question (the tube on the anchor polyline) and
/// can stand clear where this reports an overlap.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteSolvedInterference {
    /// Every pose the motion reached, in order. Poses past `stopped_at` were never visited:
    /// they are absent here too.
    pub samples: Vec<RouteSolvedSample>,
    /// How many pose-and-part pairs were decided: an overlap or a certified no-overlap.
    pub decided: usize,
    /// How many were left without a verdict: uncertain or unchecked. A reply with a nonzero
    /// `undecided` never says the cable stands clear.
    pub undecided: usize,
}
