//! The I/O schemas of the saved-route commands: `route.create`, `route.list`, `route.edit`
//! and `route.delete` (part of #3719). Their anchors are `route.check`'s form.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::motion::require;
use super::route_check::{RouteAnchorParam, RouteGuideParam, guide_radius_schema, route_key, route_schema};
use super::types::present;

/// Where a branch route starts on its parent route: the parent route (id or name) and the anchor
/// index on it (0 first, in the parent's anchor list).
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = branch_required)]
pub struct RouteBranchParam {
    #[serde(default, deserialize_with = "route_key", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "route_schema")]
    pub route: Option<Value>,
    /// The anchor index on the parent route where this branch starts (0 first). Not one that is
    /// `round` or `slides`: the cable has no fixed place there.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "usize")]
    pub anchor: Option<usize>,
}

fn branch_required(schema: &mut schemars::Schema) {
    require(schema, "route");
    require(schema, "anchor");
}

/// Make a saved cable route from anchors in `route.check`'s form. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RouteCreateParams {
    /// The route's anchors, in order along it: 2 to 64 (or 1 to 63 after the split when `from`
    /// is given, so 2 to 64 in all), as `route.check` takes them. Each is resolved to the part
    /// as shown and kept in that part's local coordinates. A shorthand occurrence with multiple
    /// placements requires its full occurrence path.
    pub anchors: Vec<RouteAnchorParam>,
    /// Start this route as a branch from an existing route's anchor: `{route: id|name, anchor}`.
    /// Anchor 0 of the new route follows that parent anchor whenever the parent or assembly
    /// moves, and `anchors` lists the branch's own anchors after the split. The inherited anchor
    /// takes no `direction` or `normal` of the branch's own. Default: none (a standalone route).
    #[serde(default)]
    pub from: Option<RouteBranchParam>,
    /// The route's name. Default: "Route" and the first number no route's name has.
    #[serde(default)]
    pub name: Option<String>,
    /// The cable's outside diameter, in mm (above 0). Default: none.
    #[serde(default)]
    pub od: Option<f64>,
    /// The cable's length on each span, in mm: one a span, each at least its anchors'
    /// distance. With it, `route.check` solves the shape the cable takes. Give this or
    /// `cut_length`, not both. Default: none (the route is a path).
    #[serde(default)]
    pub lengths: Option<Vec<f64>>,
    /// The length the cable is cut to, in mm: shared out over the spans as laid at the pose
    /// shown (each its anchors' distance, and the spare in proportion to those distances), and
    /// saved as `lengths`. Give this or `lengths`, not both.
    #[serde(default)]
    pub cut_length: Option<f64>,
    /// The cable's cross-section when it is flat: `{kind: "ribbon", width, thickness}` (mm).
    /// A ribbon route has no `od` and no lengths (a flat cable of set lengths is not solved
    /// yet); its anchors' `normal`s hold its face. Default: none (a round cable of `od`).
    #[serde(default)]
    pub section: Option<RouteSectionParam>,
    /// The rounded-edge support the cable is installed against: the guide `route.check`
    /// reads, `{occurrence, point, along, normal, radius}`. Solving, `route.accept` and the
    /// Cable body keep the cable around the corner as the parts move — pushed, never pulled.
    /// Needs `od` and `lengths` or `cut_length`. Not with a ribbon `section`. Default: none.
    #[serde(default)]
    pub guide: Option<RouteGuideParam>,
    /// The wires the route carries along its whole length, 1 to 1024. Its thickness then comes
    /// from them, as `lay` runs them, and `od` is not read; `route.body` sweeps each wire as a
    /// body of its own colour. Not with a ribbon `section`. Default: none (one cable of `od`).
    #[serde(default)]
    pub wires: Option<Vec<RouteWireParam>>,
    /// How `wires` run along each other. Not read without them. Default: `{kind: "parallel"}`.
    #[serde(default)]
    pub lay: Option<RouteLayParam>,
    /// What covers the wires, or the one cable of `od`: its wall adds to the route's thickness,
    /// and `route.body` sweeps it. Not with a ribbon `section`. Default: none.
    #[serde(default)]
    pub sheath: Option<RouteSheathParam>,
}

/// One wire a route carries.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RouteWireParam {
    /// What it is called, unlike the route's other wires. A branch's wire goes on from the
    /// trunk's wire of the same id. Default: "W" and its place in the list (1 first).
    #[serde(default)]
    pub id: Option<String>,
    /// Its conductor: `"22 AWG"` (0 to 36) or `"0.5 mm2"` (above 0, at most 60).
    pub gauge: String,
    /// Its insulation: silicone, PTFE, UL1007, UL1061, TXL, Cat6a or coax. Default: hookup PVC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub insulation: Option<String>,
    /// Its IEC 60757 colour code, such as `"RD"`, `"BK"` or `"GNYE"`. Default: `"BK"`.
    #[serde(default)]
    pub color: Option<String>,
    /// Its outside diameter without any shield, in mm (above 0, at most 1000). Default: the
    /// usual for its gauge and insulation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub od_mm: Option<f64>,
    /// Whether it has a shield of its own. Default: false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shielded: bool,
}

/// How a route's wires run along each other.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RouteLayParam {
    /// Side by side.
    Parallel,
    /// Turning as one.
    Twisted {
        /// The length of one turn, in mm (above 0). Default: 26 for a pair, 64 for more.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pitch_mm: Option<f64>,
    },
    /// Woven through each other.
    Braided {
        /// The length after which each wire is back in its place, in mm (above 0). Default: 54.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pitch_mm: Option<f64>,
    },
}

/// What a sheath is, which sets its usual wall.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RouteSheathKindParam {
    /// Expandable braided PET sleeving (0.6 mm).
    #[default]
    PetBraid,
    /// Corrugated loom (1.5 mm).
    CorrugatedLoom,
    /// Heat-shrink tubing (0.5 mm).
    Heatshrink,
    /// Wrapped harness tape (0.25 mm).
    Tape,
    /// Extruded PVC or silicone sleeve (0.8 mm).
    PvcSleeve,
    /// Anything else (0.5 mm).
    Custom,
}

/// What covers a route, and where along it.
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RouteSheathParam {
    /// Default: `pet_braid`.
    #[serde(default)]
    pub kind: RouteSheathKindParam,
    /// Its wall thickness, in mm (0 to 100; modelled at least 0.01 thick). Default: the usual for
    /// its kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall_mm: Option<f64>,
    /// Its IEC 60757 colour code. Default: dark grey.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// The lengths left bare at the route's start and end, in mm (0 or more). Default: `[0, 0]`.
    #[serde(default)]
    pub bare_ends_mm: [f64; 2],
    /// Stretches peeled open to show what is inside, each `[from, to]` along the route in mm, at
    /// most 64. Default: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows_mm: Vec<[f64; 2]>,
    /// The length of the heat-shrink cuff at each end of each sleeve, in mm (0: no cuffs).
    /// Default: 0.
    #[serde(default)]
    pub cuff_mm: f64,
}

/// A cable's cross-section that is not round.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RouteSectionParam {
    /// A flat cable (a ribbon): `width` across its face and `thickness` through it, in mm,
    /// each above 0, the width at least the thickness. It bends over its face; `route.check`
    /// flags a bend in its own plane (edgewise) and reports its twist.
    Ribbon {
        /// Across its face, mm.
        width: f64,
        /// Through it, mm.
        thickness: f64,
    },
}

/// Change a saved route: its name, its outside diameter, or its whole list of anchors. One
/// undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = route_required)]
pub struct RouteEditParams {
    // Optional in the type and required in the schema (`route_required`), as Motion Trace's
    // point: left out, the handler refuses it with its own message.
    #[serde(default, deserialize_with = "route_key", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "route_schema")]
    pub route: Option<Value>,
    /// The route's new anchors, replacing them all, in `route.check`'s form (when the route
    /// branches with `from`, these are the branch's own anchors after the split). Default: keep
    /// them. A branch of this route stays with the place it starts from as anchors are added,
    /// taken out or reordered, and goes with that anchor when it is moved; an edit that takes it
    /// out is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchors: Option<Vec<RouteAnchorParam>>,
    /// Change where this route branches from (`{route: id|name, anchor}`), `null` to detach it
    /// into a standalone route, or omit to keep it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<RouteBranchParam>")]
    pub from: Option<Option<RouteBranchParam>>,
    /// The route's new name; blank text keeps the name.
    #[serde(default)]
    pub name: Option<String>,
    /// The route's new outside diameter, in mm (above 0). `null` clears it; omit to keep it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<f64>")]
    pub od: Option<Option<f64>>,
    /// The cable's new length on each span, in mm, as `route.create` takes it. `null` clears
    /// the lengths (the route becomes a path); omit to keep them.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<Vec<f64>>")]
    pub lengths: Option<Option<Vec<f64>>>,
    /// A new cut length, shared out over the spans as laid at the pose shown, as
    /// `route.create` takes it. Not with `lengths`.
    #[serde(default)]
    pub cut_length: Option<f64>,
    /// The route's new cross-section, as `route.create` takes it. `null` clears it (a round
    /// cable again); omit to keep it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<RouteSectionParam>")]
    pub section: Option<Option<RouteSectionParam>>,
    /// The route's new rounded-edge support, as `route.create` takes it. `null` clears it
    /// (the cable is solved free of supports); omit to keep it. Changing it clears the
    /// accepted installation.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<RouteGuideParam>")]
    pub guide: Option<Option<RouteGuideParam>>,
    /// The route's new wires, replacing them all, as `route.create` takes them. `null` or `[]`
    /// clears them (one cable of `od` again); omit to keep them.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<Vec<RouteWireParam>>")]
    pub wires: Option<Option<Vec<RouteWireParam>>>,
    /// How the wires run now, as `route.create` takes it. `null` clears it (side by side); omit
    /// to keep it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<RouteLayParam>")]
    pub lay: Option<Option<RouteLayParam>>,
    /// The route's new sheath, as `route.create` takes it. `null` takes it off; omit to keep it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<RouteSheathParam>")]
    pub sheath: Option<Option<RouteSheathParam>>,
}

/// List the saved routes. Takes an empty object.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RouteListParams {}

/// Delete a saved route. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = route_required)]
pub struct RouteDeleteParams {
    #[serde(default, deserialize_with = "route_key", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "route_schema")]
    pub route: Option<Value>,
}

/// Add the cable's body for a saved route to the timeline: a Cable feature that sweeps the
/// route's outside diameter along the cable where the parts are placed, rebuilt whenever a joint
/// or an edit moves a part the route is tied to, and seen by interference checks and exports.
/// A route with `wires` or a `sheath` gives one body a wire, and one each sleeve and cuff.
/// A route with lengths lays the cable as the shape `route.check` solves (solved afresh at each
/// rebuild); one without, along its anchors with its rounded corners. Only in the top assembly.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = route_required)]
pub struct RouteBodyParams {
    #[serde(default, deserialize_with = "route_key", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "route_schema")]
    pub route: Option<Value>,
    /// For a route without lengths: the bend radius, in mm (above 0), at which the body rounds
    /// every corner the route turns at and does not round itself, without changing the route.
    /// Where that arc does not fit between a corner's neighbours, the corner is rounded as
    /// large as fits and the feature's warning names it. Not for a route with lengths, whose
    /// body is the cable's solved shape. Default: none (such a corner is refused).
    #[serde(default)]
    pub corner_radius: Option<f64>,
    #[serde(flatten, deserialize_with = "super::types::feature_common")]
    pub common: super::types::FeatureCommon,
}

fn route_required(schema: &mut schemars::Schema) {
    require(schema, "route");
}

/// Read an outside right-angle guide from a part, as `route.edit` keeps it. The guide extends
/// indefinitely along the edge. Check the actual parts with `route.check`'s `solved_against`.
/// Changing the guide clears the accepted installation. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields, transform = route_guide_required)]
pub struct RouteGuideReadParams {
    #[serde(default, deserialize_with = "route_key", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "route_schema")]
    pub route: Option<Value>,
    /// A world point (mm) within 0.001 mm of a single edge as shown: a convex straight corner
    /// or an end arc or tangent edge of an outside quarter round. Seams, splines and ambiguous
    /// picks (including vertices and coincident copies) are refused.
    pub edge: [f64; 3],
    /// A sharp corner needs a virtual round's radius in mm (above 0, at most 1e6). This does
    /// not round the part or set the cable's minimum bend radius. For a real round this only
    /// checks the radius; the part's own radius is kept.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "guide_radius_schema")]
    pub radius: Option<f64>,
    /// Swap the support and far face directions. This does not change the obstacle or force
    /// contact on either face. Default: false.
    #[serde(default)]
    pub flip: Option<bool>,
}

fn route_guide_required(schema: &mut schemars::Schema) {
    require(schema, "route");
    require(schema, "edge");
}

/// What `route.guide` returns: the route now carrying the guide, and the guide as it was read.
#[derive(Debug, Serialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RouteGuided {
    /// The route's id, unchanged.
    pub route: u64,
    /// The route's name, unchanged.
    pub name: String,
    /// The support as it was read from the edge and kept: the part it sits on, the corner's
    /// point, the two directions and the radius, all in world mm at the pose shown.
    pub guide: RouteGuideShown,
}

/// A guide read off an edge, in world mm at the pose shown.
#[derive(Debug, Serialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RouteGuideShown {
    /// The part the corner sits on: an occurrence name, as `route.list` shows it.
    pub occurrence: String,
    /// The corner's point: on the edge, or where the rounded corner's faces would meet.
    pub point: [f64; 3],
    /// Out of the face the cable leans on.
    pub normal: [f64; 3],
    /// Across the corner, from that face towards the far one.
    pub along: [f64; 3],
    /// The corner's radius, in mm.
    pub radius: f64,
}

/// What `route.create` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteCreated {
    /// The new route's id.
    pub route: u64,
    /// The new route's name.
    pub name: String,
    /// How many anchors the route lists.
    pub anchors: usize,
    /// How thick the route is with its wires and sheath, in mm, not counting cuffs. Omitted for
    /// one plain cable of `od`, and where it has no size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_od_mm: Option<f64>,
    /// How many wires the route carries; omitted without `wires`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wire_count: Option<usize>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `route.edit` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteEdited {
    /// The route's id, unchanged by the edit.
    pub route: u64,
    /// The route's name.
    pub name: String,
    /// How thick the route is with its wires and sheath, in mm, not counting cuffs. Omitted for
    /// one plain cable of `od`, and where it has no size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_od_mm: Option<f64>,
    /// How many wires the route carries; omitted without `wires`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wire_count: Option<usize>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `route.delete` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteDeleted {
    /// The deleted route's id.
    pub route: u64,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One anchor of a listed route: where it sits now, or why it cannot be read.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum RouteAnchorShown {
    /// The anchor resolves: the occurrence it sits on, by name, and its world point.
    At {
        /// The anchor's place in the route's list (0 first).
        anchor: usize,
        /// The occurrence the anchor sits on, by name ("root" for the root).
        occurrence: String,
        /// The exact occurrence path from the root (empty for the root itself). Pass this as
        /// `occurrence` when creating or editing a route from these anchors.
        path: Vec<u64>,
        /// The anchor's world point, in mm, at the shown placement. Pass this as `point`.
        at: [f64; 3],
        /// The anchor's own bend radius in mm, or `null` if none was given.
        radius: Option<f64>,
        /// Whether the cable may round past this corner instead of passing through it.
        round: bool,
        /// The cable's direction at the anchor, as a world direction at the shown placement,
        /// or `null`: none was given. Pass this as `direction`.
        direction: Option<[f64; 3]>,
        /// Whether the cable slides through the anchor instead of being tied there.
        slides: bool,
        /// A flat cable's face normal at the anchor, as a world direction at the shown
        /// placement, or `null`: none was given. Pass this as `normal`.
        normal: Option<[f64; 3]>,
    },
    /// The anchor is broken: its part was deleted, suppressed, reparented or replaced, or the
    /// linked source under it was re-read. The route keeps it until it is re-attached.
    Broken {
        /// The anchor's place in the route's list (0 first).
        anchor: usize,
        reason: RouteAnchorBroken,
    },
}

/// Why a saved route's anchor is broken.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RouteAnchorBroken {
    /// The occurrence path no longer resolves: an instance on it is gone, suppressed, or no
    /// longer under the one before it.
    Path,
    /// The anchor does not have a finite world point.
    Point,
    /// The path now places a different component than the anchor was made on: the part was
    /// replaced.
    Component,
    /// The linked source under the anchor changed: the part was re-sourced. Re-attach the
    /// anchor to accept the new source.
    Source,
    /// The parent route or split anchor this branch starts from is missing, out of range or
    /// forms a cycle.
    Parent,
}

/// A breakout relationship on a listed route (its parent route and split anchor, or a child
/// branch leaving this route at that anchor).
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct RouteBranchListed {
    /// The related route's id.
    pub route: u64,
    /// The related route's name.
    pub name: String,
    /// The split anchor index on the parent route (0 first).
    pub anchor: usize,
}

/// One listed route.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteShown {
    /// The route's id.
    pub route: u64,
    /// The route's name.
    pub name: String,
    /// The route's outside diameter, in mm, or `null`: none was given.
    pub od: Option<f64>,
    /// The route's anchors, in order, each with where it sits or why it cannot be read. For a
    /// branch route, anchor 0 is the live split anchor inherited from its parent route.
    pub anchors: Vec<RouteAnchorShown>,
    /// The cable's length on each span, in mm, or `null`: the route is a path.
    pub lengths: Option<Vec<f64>>,
    /// The cable's cross-section when it is flat, or `null`: a round cable of `od`.
    pub section: Option<RouteSectionParam>,
    /// The route's rounded-edge support: where it sits now, or why it cannot be read.
    pub support: Option<RouteSupportShown>,
    /// The installation the user accepted, or `null`: none was (the solve starts cold).
    pub accepted: Option<RouteAcceptedListed>,
    /// Where this route branches from, when it is a branch; omitted on standalone routes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<RouteBranchListed>,
    /// Direct child routes that branch off this route; omitted when none do.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub branches: Vec<RouteBranchListed>,
    /// This route's own physical length at the shown pose, in mm (its set lengths, rounded
    /// centreline, or straight polyline — not counting any parent trunk prefix). Omitted when
    /// any anchor is broken or a rounded path cannot be laid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segment_length_mm: Option<f64>,
    /// End-to-end conductor length from the harness root through every parent trunk prefix up
    /// to its split anchor plus this branch's own length, in mm, at the shown pose. Omitted on
    /// standalone routes or when any anchor along the ancestor chain is broken.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conductor_length_mm: Option<f64>,
    /// How thick the route is with its wires and sheath, in mm, not counting cuffs. Omitted for
    /// one plain cable of `od`, and where it has no size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_od_mm: Option<f64>,
    /// How many wires the route carries; omitted without `wires`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wire_count: Option<usize>,
    /// The wires it carries; omitted when none are saved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wires: Vec<RouteWireParam>,
    /// How its wires run; omitted when not saved (side by side).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lay: Option<RouteLayParam>,
    /// What covers it; omitted without a sheath.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheath: Option<RouteSheathParam>,
}

/// An accepted installation, as `route.list` reads it back.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteAcceptedListed {
    /// How many spans its centreline lists.
    pub spans: usize,
    /// Its whole length, in mm.
    pub length_mm: f64,
}

/// A listed route's rounded-edge support: where it sits now, or why it cannot be read.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum RouteSupportShown {
    /// The support resolves: the occurrence it sits on, by name, the corner's world point
    /// and directions at the shown placement, and its rounding.
    At {
        /// The occurrence the support sits on, by name ("root" for the root).
        occurrence: String,
        /// The exact occurrence path from the root (empty for the root itself). Pass this as
        /// `occurrence` when giving the support again.
        path: Vec<u64>,
        /// The corner's world point, in mm, at the shown placement. Pass this as `point`.
        at: [f64; 3],
        /// Across the edge from the support towards the far side, as a world direction at
        /// the shown placement. Pass this as `along`.
        along: [f64; 3],
        /// Out of the support face, as a world direction at the shown placement. Pass this
        /// as `normal`.
        normal: [f64; 3],
        /// The corner's rounding, in mm.
        radius: f64,
    },
    /// The support is broken: its part was deleted, suppressed, reparented or replaced, or
    /// the linked source under it was re-read. The route keeps it until it is re-attached.
    Broken { reason: RouteAnchorBroken },
}

/// Accept a route's installation: solve the cable's shape where the parts are placed now and
/// save it on the route, with the anchor placements it was accepted at. Route Check's pose
/// chain and the Cable body's rebuild are seeded from it, so a cable with two mirror shapes
/// follows the side the user installed instead of whichever side a cold solve lands on. One
/// undo step. Editing the route's anchors or lengths clears it.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = route_required)]
pub struct RouteAcceptParams {
    #[serde(default, deserialize_with = "route_key", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "route_schema")]
    pub route: Option<Value>,
}

/// What `route.accept` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteAccepted {
    /// The route's id, unchanged by the acceptance.
    pub route: u64,
    /// The route's name.
    pub name: String,
    /// How many spans the accepted installation's centreline lists.
    pub spans: usize,
    /// The accepted installation's whole length, in mm.
    pub length_mm: f64,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `route.list` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteListed {
    /// The design's routes.
    pub routes: Vec<RouteShown>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
