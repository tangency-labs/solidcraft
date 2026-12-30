//! The I/O schemas of the saved-route commands: `route.create`, `route.list`, `route.edit`
//! and `route.delete` (part of #3719). Their anchors are `route.check`'s form.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::motion::require;
use super::ports::PortOrClipRef;
use super::route_check::{RouteAnchorParam, route_key, route_schema};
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
    /// placements requires its full occurrence path. An anchor on a `port` or `clip` stays with
    /// it instead: its place, direction and `slides` are the port's or clip's whenever either is
    /// moved or edited.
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
    /// Optional explicit conductors carried by this route (multi-conductor bundle). When set,
    /// `CableBody` sweeps individual colour-coded conductor tubes and auto-sizes the bundle OD.
    #[serde(default)]
    pub wires: Option<Vec<RouteWireParam>>,
    /// How a multi-conductor bundle's strands run along the route (`auto`, `parallel`, `twisted`,
    /// `braided`). Default: none (`auto` when conductors are present).
    #[serde(default)]
    pub lay: Option<RouteLayParam>,
    /// Optional peelable outer sheath/sleeving covering the bundle (with optional `bare_ends_mm`,
    /// peeled `windows_mm`, and heat-shrink `cuff_mm`).
    #[serde(default)]
    pub sheath: Option<RouteSheathParam>,
    /// Whether this route crosses a moving/flexing joint (triggers strain-relief & dynamic bend
    /// checks). Default: `false`.
    #[serde(default)]
    pub is_dynamic: bool,
    /// Optional explicit minimum bend-radius factor in bundle outer diameters (1…50). Defaults to
    /// `6.0` when `is_dynamic`, else `4.0`.
    #[serde(default)]
    pub min_bend_factor: Option<f64>,
    /// How a round route without fixed lengths lays its centreline (`straight` or `spline`).
    /// Default: none (auto: smooth C¹ tangent spline on harness routes with ports, clips,
    /// conductors or a sheath that do not explicitly round corners; straight+fillets otherwise).
    /// A route with lengths or a ribbon `section` keeps the shape those give it.
    #[serde(default)]
    pub curve: Option<RouteCurveParam>,
}

/// How a round route without fixed lengths lays its centreline between anchors.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RouteCurveParam {
    /// Straight spans between anchors with circular-arc fillets at rounded corners.
    Straight,
    /// Smooth C¹ cubic Hermite / Bézier spline honouring port exits, stubs, clip axes and branch
    /// tangents.
    Spline,
}

/// One conductor explicitly carried by a cable route.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[schemars(deny_unknown_fields)]
pub struct RouteWireParam {
    /// Wire identifier (e.g. `"W1:1"`). Defaults to `"W:<index>"` if blank.
    #[serde(default)]
    pub id: String,
    /// Conductor gauge (e.g. `"20 AWG"`, `"0.5 mm2"`).
    pub gauge: String,
    /// Optional insulation class (`silicone`, `ptfe`, `ul1007`, `ul1061`, `txl`, `cat6a`, `coax`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub insulation: Option<String>,
    /// IEC 60757 color code (e.g. `"RD"`, `"BK"`, `"YE"`, `"GN"`). Default: `"BK"`.
    #[serde(default)]
    pub color: Option<String>,
    /// Optional explicit jacket outer diameter override, in mm (above 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub od_mm: Option<f64>,
    /// Whether this conductor has its own shield. Default: `false`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shielded: bool,
    /// Optional 1-based pin index at the route's start port for pin fan-out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_pin: Option<u32>,
    /// Optional 1-based pin index at the route's end port for pin fan-out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_pin: Option<u32>,
}

/// How conductors run along a multi-conductor bundle.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RouteLayParam {
    Auto,
    Parallel,
    Twisted {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pitch_mm: Option<f64>,
    },
    Braided {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pitch_mm: Option<f64>,
    },
}

/// Outer protective covering kind for a bundle sheath.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RouteSheathKindParam {
    #[default]
    PetBraid,
    CorrugatedLoom,
    Heatshrink,
    Tape,
    PvcSleeve,
    Custom,
}

/// Outer peelable sheath/sleeving specification on a route.
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema, PartialEq)]
#[schemars(deny_unknown_fields)]
pub struct RouteSheathParam {
    #[serde(default)]
    pub kind: RouteSheathKindParam,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mpn: Option<String>,
    /// Lengths left bare at the start and end of the route, in mm (default `[0, 0]`).
    #[serde(default)]
    pub bare_ends_mm: [f64; 2],
    /// Peeled inspection windows along the route (`[[from_mm, to_mm], …]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows_mm: Vec<[f64; 2]>,
    /// Heat-shrink cuff length at sleeve ends, in mm (default `0`).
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
    /// Replace the route's explicit conductors; `null` or `[]` clears them; omit to keep them.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<Vec<RouteWireParam>>")]
    pub wires: Option<Option<Vec<RouteWireParam>>>,
    /// Change the bundle lay mode; `null` clears it; omit to keep it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<RouteLayParam>")]
    pub lay: Option<Option<RouteLayParam>>,
    /// Change the peelable outer sheath; `null` clears it; omit to keep it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<RouteSheathParam>")]
    pub sheath: Option<Option<RouteSheathParam>>,
    /// Mark or unmark this route as flexing across a moving joint; omit to keep it.
    #[serde(default)]
    pub is_dynamic: Option<bool>,
    /// Change the minimum bend-radius factor in bundle outer diameters; `null` clears it back to
    /// the default (`6.0` dynamic / `4.0` static); omit to keep it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<f64>")]
    pub min_bend_factor: Option<Option<f64>>,
    /// Change how a round route without fixed lengths lays its centreline (`straight` or `spline`);
    /// `null` clears it back to auto; omit to keep it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<RouteCurveParam>")]
    pub curve: Option<Option<RouteCurveParam>>,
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

/// What `route.create` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteCreated {
    /// The new route's id.
    pub route: u64,
    /// The new route's name.
    pub name: String,
    /// How many anchors the route lists.
    pub anchors: usize,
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
        /// The saved port the anchor sits on. Pass its id as `port`, instead of `occurrence` and
        /// `point`. Left out for an anchor on none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        port: Option<PortOrClipRef>,
        /// The saved clip the anchor runs through. Pass its id as `clip`, instead of
        /// `occurrence` and `point`. Left out for an anchor on none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<PortOrClipRef>,
        /// The anchor's own bend radius in mm, or `null` if none was given.
        radius: Option<f64>,
        /// Whether the cable may round past this corner instead of passing through it.
        round: bool,
        /// The cable's direction at the anchor, as a world direction at the shown placement,
        /// or `null`: none was given and it sits on no port or clip that gives one. Pass this as
        /// `direction` (leave it out on a `port` or `clip` to keep following its own).
        direction: Option<[f64; 3]>,
        /// Whether the cable slides through the anchor instead of being tied there; on a clip,
        /// as the clip says.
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
        /// The saved port the anchor sits on. Left out for an anchor on none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        port: Option<PortOrClipRef>,
        /// The saved clip the anchor runs through. Left out for an anchor on none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<PortOrClipRef>,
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
    /// The connector port the anchor sits on is not in the design.
    Port,
    /// The routing clip the anchor runs through is not in the design.
    Clip,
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
    /// Effective bundle outer diameter (mm) including active conductors and outer sheath wall.
    /// Omitted when identical to `od` or not sized.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_od_mm: Option<f64>,
    /// Number of active conductors carried by this route (explicit `wires` or netlist-assigned).
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub wire_count: usize,
    /// Explicit conductors saved on this route. Omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wires: Vec<RouteWireParam>,
    /// Bundle lay mode saved on this route. Omitted when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lay: Option<RouteLayParam>,
    /// Outer sheath specification saved on this route. Omitted when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheath: Option<RouteSheathParam>,
    /// Whether this route is marked dynamic/flexing. Omitted when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_dynamic: bool,
    /// Optional explicit minimum bend-radius factor in bundle outer diameters. Omitted when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_bend_factor: Option<f64>,
    /// Explicit curve mode (`straight` or `spline`) saved on this route. Omitted when auto/unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve: Option<RouteCurveParam>,
}

fn is_zero_usize(v: &usize) -> bool {
    *v == 0
}

/// An accepted installation, as `route.list` reads it back.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteAcceptedListed {
    /// How many spans its centreline lists.
    pub spans: usize,
    /// Its whole length, in mm.
    pub length_mm: f64,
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
