//! Command dialogs (shown at the right of the viewport). A dialog collects values and selection
//! inputs (geometry picked in the viewport, never typed), then runs its command; it never
//! changes the design itself. Things selected before the command starts become its input.

use cad_geom::det::DetMath;
use solidcraft_engine::geom::prelude::*;
use std::hash::{Hash, Hasher};

pub(crate) use cad_values::Vec3;
use serde_json::{Map, Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::Session;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::{
    AxisRef, Direction, DomeShape, FeatureKind, FilletStyle, HoleKind, Operation, PatternAddress, PatternDistance, PatternKind, PatternMember,
    PlaneRef, ProfileSel, ThinSide,
};
use solidcraft_engine::geom::Aabb3;

use crate::SolveApp;
use crate::selection::{
    self, AXES, AXIS_PICKS, Accept, BODIES, CURVES, EDGES, FACES, PLANAR_FACES, PLANES, PROFILES, SelInput, SelectionExt as _, point_value as pt,
    polyline_mid,
};
use crate::tool_modifiers::{Audit, Scope, ToolModifiers};
use crate::viewport::Hit;
use solidcraft_theme::Tokens;

#[path = "dialogs_auto.rs"]
mod auto;
#[path = "dialogs_dense.rs"]
mod dense;
mod pick_list;
#[path = "dialogs_split_trim.rs"]
pub(crate) mod split_trim;
#[path = "dialogs_targets.rs"]
pub(crate) mod targets;
pub mod tool_body;
#[path = "tool_definitions.rs"]
mod tool_definitions;
pub(crate) use auto::Auto;
pub(crate) use dense::angle_step;
pub(crate) use dense::name_row;
#[cfg(test)]
pub(crate) use dense::primitive_label;
pub(crate) use dense::{AXIS_OFFSETS, axis_offsets};
pub(crate) use targets::AutoTargets;
#[path = "dialogs_transform_face.rs"]
pub(crate) mod transform_face;

const SELECT_ONLY: &[Scope] = &[Scope::Selection, Scope::FeaturePreview];
const SELECT_MANIP: &[Scope] = &[Scope::Selection, Scope::Manipulator, Scope::FeaturePreview];

/// Per-tool modifier descriptors owned by this host file (SOLID / construct / inspect dialogs).
pub const MODIFIERS: &[ToolModifiers] = &[
    ToolModifiers { tool: "sketch.create", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.extrude", scopes: SELECT_MANIP, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.revolve", scopes: SELECT_MANIP, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.fillet", scopes: SELECT_MANIP, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.chamfer", scopes: SELECT_MANIP, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.shell", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.draft", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.mirror", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.rib", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.web", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.emboss", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.replace_face", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.boundary_fill", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.align", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "scan.align", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.remove", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    // Pattern parameters are dialog-only - no viewport modifier chords.
    ToolModifiers { tool: "solid.pattern.path", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.pattern.rectangular", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.pattern.circular", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.pipe", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.bounding_solid", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "construct.plane.offset", scopes: SELECT_MANIP, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "construct.plane.along_path", scopes: SELECT_MANIP, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "construct.plane.at_angle", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.split_body", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.scale", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.offset_face", scopes: SELECT_MANIP, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.transform_face", scopes: SELECT_MANIP, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.thread", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "material.assign", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "inspect.section", scopes: SELECT_MANIP, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "inspect.measure", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.loft", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.sweep", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    // Move: no Alt-copy / inventable chords; inherits Selection + Manipulator only.
    ToolModifiers { tool: "solid.move", scopes: SELECT_MANIP, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.hole", scopes: SELECT_MANIP, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.box", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.cylinder", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.sphere", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.torus", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.cone", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.wedge", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.coil", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "solid.combine", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
];

pub(crate) const OPS: [&str; 4] = ["new", "join", "cut", "intersect"];
pub(crate) const OP_LABELS: [&str; 4] = ["New Body", "Join", "Cut", "Intersect"];

/// Whether `kind` is a feature whose command takes `body_name`, and if so whether its operation is
/// New Body (or Extrude's New Component, which has no entry in [`OPS`]): only then does the
/// feature name a body of its own (#20776).
pub(crate) fn body_name_slot(kind: &Kind) -> Option<bool> {
    let operation = match kind {
        Kind::Extrude { operation, .. }
        | Kind::Revolve { operation, .. }
        | Kind::Loft { operation, .. }
        | Kind::Sweep { operation, .. }
        | Kind::Primitive { operation, .. } => *operation,
        _ => return None,
    };
    Some(OPS.get(operation).copied().unwrap_or("new") == "new")
}

/// The primitives whose cut can keep the material it removes (#29393): every one with an
/// operation.
pub(crate) const KEEP_REMOVED_PRIMITIVES: [&str; 7] =
    ["solid.box", "solid.cylinder", "solid.sphere", "solid.torus", "solid.cone", "solid.wedge", "solid.coil"];

/// Whether the window's feature cuts with an operation that can keep the material it removes
/// (#29393): an Extrude, Revolve, Loft, Sweep, Pipe, Thicken or solid primitive set to Cut.
pub(crate) fn keep_removed_offered(kind: &Kind) -> bool {
    match kind {
        Kind::Extrude { operation, .. }
        | Kind::Revolve { operation, .. }
        | Kind::Loft { operation, .. }
        | Kind::Sweep { operation, .. }
        | Kind::Pipe { operation, .. }
        | Kind::SolidSweep { operation, .. }
        | Kind::Surface(crate::dialogs_surface::Surf::Thicken { operation, .. }) => OPS.get(*operation) == Some(&"cut"),
        Kind::Primitive { cmd, operation, .. } => KEEP_REMOVED_PRIMITIVES.contains(cmd) && OPS.get(*operation) == Some(&"cut"),
        _ => false,
    }
}

/// Whether the window's cut keeps the material it removes as a new body: Keep Removed Material
/// is ticked, and the operation is still Cut.
pub(crate) fn keeps_removed(d: &Dialog) -> bool {
    keep_removed_offered(&d.kind) && d.extra.get("keep_removed").and_then(Value::as_bool) == Some(true)
}

/// The body name typed in a dialog's Body Name row: what a New Body feature names its body. Empty
/// is no name, so the command names the body as it always has.
pub(crate) fn typed_body_name(d: &Dialog) -> Option<&str> {
    d.extra.get("body_name").and_then(Value::as_str).map(str::trim).filter(|name| !name.is_empty())
}

/// Keep Removed Material is sent only with Cut (#29393): a window switched to another operation
/// drops it. An edit's `timeline.redefine` holds the feature's parameters under `params`.
fn apply_keep_removed(d: &Dialog, cmds: &mut [(String, Value)]) {
    if keep_removed_offered(&d.kind) {
        return;
    }
    for (cmd, params) in cmds.iter_mut() {
        let target = if cmd == "timeline.redefine" { params.get_mut("params") } else { Some(params) };
        if let Some(map) = target.and_then(Value::as_object_mut) {
            map.remove("keep_removed");
        }
    }
}

/// Send the typed body name as `body_name` when the operation is New Body, or a Cut that keeps
/// the material it removes (#29393), and no stale one (from a feature opened for editing, then
/// switched to Join or Cut) otherwise. Every command the dialog made loses any copied name, and
/// only the first, the one that makes the body, gets the typed one. An edit's
/// `timeline.redefine` holds the feature's parameters under `params`.
fn apply_body_name(d: &Dialog, cmds: &mut [(String, Value)]) {
    let Some(new_body) = body_name_slot(&d.kind) else { return };
    let name = typed_body_name(d).filter(|_| new_body || keeps_removed(d));
    for (i, (cmd, params)) in cmds.iter_mut().enumerate() {
        let target = if cmd == "timeline.redefine" { params.get_mut("params") } else { Some(params) };
        let Some(map) = target.and_then(Value::as_object_mut) else { continue };
        map.remove("body_name");
        if let (0, Some(name)) = (i, name) {
            map.insert("body_name".into(), json!(name));
        }
    }
}

/// A pipe's section: a solid rod or a hollow tube, which has a wall (#18344).
pub(crate) const PIPE_TYPES: [&str; 2] = ["Solid", "Hollow"];

/// A Solid Sweep's motions, in the window's order, as the command names them.
pub(crate) const SOLID_SWEEP_MOTIONS: [&str; 4] = ["path", "slide", "turn", "screw"];
/// Their labels.
pub(crate) const SOLID_SWEEP_MOTION_LABELS: [&str; 4] = ["Path", "Slide", "Turn", "Screw"];
/// The world axes a Solid Sweep's window offers for a slide's direction or a turn's axis.
pub(crate) const WORLD_AXES: [&str; 3] = ["X", "Y", "Z"];
/// [`WORLD_AXES`] and, for an edited Solid Sweep whose direction or axis is none of
/// them, that saved direction, so the row shows the axis the sweep uses.
pub(crate) const WORLD_AXES_OR_SAVED: [&str; 4] = ["X", "Y", "Z", "ui.solid_sweep_saved_direction"];
/// The Axis row's place for a saved direction that is not a world axis, in [`WORLD_AXES_OR_SAVED`].
pub(crate) const SAVED_AXIS: usize = 3;

/// A saved motion's place in [`SOLID_SWEEP_MOTIONS`].
fn solid_sweep_motion_index(m: solidcraft_engine::doc::SolidSweepMotion) -> usize {
    use solidcraft_engine::doc::SolidSweepMotion as M;
    match m {
        M::Path => 0,
        M::Slide => 1,
        M::Turn => 2,
        M::Screw => 3,
    }
}

/// The Axis row's place for a saved sweep: 0, 1 or 2 where its direction is exactly +X, +Y or +Z
/// and, for a turn or a screw, its axis passes through the origin; [`SAVED_AXIS`] for any other
/// (-X, [1, 1, 0], an axis beside the origin, expressions). So X, Y and Z in that row always
/// mean the world's own axes.
fn world_axis_index(motion: usize, d: &solidcraft_engine::doc::DirExpr, origin: &solidcraft_engine::doc::PointExpr) -> usize {
    let turns = motion >= 2;
    if turns && !origin.iter().all(|c| c.as_str().trim().parse::<f64>().is_ok_and(|v| v.abs() <= 0.0)) {
        return SAVED_AXIS;
    }
    let Some(v) = solidcraft_engine::doc::literal_dir(d) else { return SAVED_AXIS };
    let is = |c: f64, want: f64| (c - want).abs() <= 0.0;
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].iter().position(|[x, y, z]| is(v.x, *x) && is(v.y, *y) && is(v.z, *z)).unwrap_or(SAVED_AXIS)
}

/// Whether the dialog `d` edits a Solid Sweep whose saved direction or axis is not one of the
/// world's: its Axis row then offers that one as well.
pub(crate) fn solid_sweep_has_saved_axis(d: &Dialog) -> bool {
    d.extra.contains_key(SOLID_SWEEP_SAVED_AXIS)
}

/// An edited Solid Sweep's saved direction or axis and its point, kept where X, Y and Z do not
/// say it ([`world_axis_index`]). While the row stands on "Saved direction", OK sends these, so
/// editing another row does not change a slide along -X or a turn about an axis off the origin.
const SOLID_SWEEP_SAVED_AXIS: &str = "solid_sweep_saved_axis";

/// Three expressions as a command takes them: numbers where they are plain numbers.
fn expr_triple_json(e: &[solidcraft_engine::doc::Expr; 3]) -> Value {
    let c = |x: &solidcraft_engine::doc::Expr| x.as_str().trim().parse::<f64>().map_or_else(|_| json!(x.as_str()), |v| json!(v));
    json!([c(&e[0]), c(&e[1]), c(&e[2])])
}
const DIRS: [&str; 5] = ["positive", "negative", "symmetric", "positive", "negative"];
/// The "Two sides" direction (a second distance the other way).
pub const TWO_SIDES: usize = 3;
/// Two sides, reversed: the first side goes against the normal and the second along it (#2700).
pub const TWO_SIDES_REVERSED: usize = 4;

/// An extrude direction with a second side.
pub fn two_sided(direction: usize) -> bool {
    direction == TWO_SIDES || direction == TWO_SIDES_REVERSED
}

/// Whether the Extrude window offers (and sends) a taper for `direction`: every direction but a
/// thin wall on two sides or symmetric, or a symmetric extrude with Symmetric Offset
/// (`symmetric_offset`), which the build does not draft yet.
pub fn extrude_taper_shown(direction: usize, thin: bool, symmetric_offset: bool) -> bool {
    let both_ways = direction == 2 || two_sided(direction);
    !(thin && both_ways) && !(direction == 2 && symmetric_offset)
}

/// Thin Extrude wall locations, as `solid.extrude` names them, and their labels.
const WALL_SIDES: [&str; 4] = ["center", "inside", "outside", "two_sides"];
const WALL_LABELS: [&str; 4] = ["Center", "Inside", "Outside", "Two Sides"];
/// What a section plane keeps: the side against its normal, the other side, or a slice about it.
const SECTION_KEEP: [&str; 3] = ["This side", "Other side", "Slice"];
/// Split Body's choices of what a face tool cuts with, as message ids, in the order of
/// `Kind::Split`'s `sheet` and the command's `tool_sheet` (#9305).
/// Convert Mesh's methods: each label's message id and the command's `method`.
pub(crate) const MESH_CONVERT_METHODS: [(&str, &str); 2] =
    [("ui.mesh_convert.method.standard", "standard"), ("ui.mesh_convert.method.reconstruct", "reconstruct")];
/// The labels of [`MESH_CONVERT_METHODS`], in its order, for the dialog's choice.
pub(crate) const MESH_CONVERT_METHOD_LABELS: [&str; 2] = [MESH_CONVERT_METHODS[0].0, MESH_CONVERT_METHODS[1].0];
pub(crate) const SPLIT_SHEETS: [&str; 3] = ["ui.split_body.cut_with.extended", "ui.split_body.cut_with.faces", "ui.split_body.cut_with.body"];
/// The `tool_sheet` of each of [`SPLIT_SHEETS`].
const SPLIT_SHEET_PARAMS: [&str; 3] = ["extended", "faces", "body"];
/// Split Body's input for the tool body's other faces, shown when the picked faces cut.
pub(crate) const SPLIT_TOOL_FACES: &str = "ui.split_body.tool_faces";
/// Split Body's input for more surface bodies that cut with the tool's, shown when the whole
/// surface body cuts (#13303).
pub(crate) const SPLIT_TOOL_BODIES: &str = "ui.split_body.tool_bodies";
/// What an extrude's first input picks: profiles or planar faces, or curves too when thin.
const EXTRUDE_ACCEPT: Accept = PROFILES | PLANAR_FACES;
const THIN_ACCEPT: Accept = PROFILES | CURVES;
/// What Project picks: model geometry, planes, axes, the origin, the curves and points of other
/// sketches, and named construction points (#12075).
const PROJECT_GEOMETRY: Accept = EDGES
    | FACES
    | selection::VERTICES
    | PLANES
    | AXES
    | selection::SKETCH_LINES
    | selection::EXTERNAL_POINTS
    | selection::ORIGIN
    | selection::CONSTRUCTION_POINTS;
/// What Intersect cuts with the sketch plane, picked one by one: faces, model edges and the
/// curves of other sketches (#10484); an edge or a sketch line gives the points where it crosses.
const INTERSECT_GEOMETRY: Accept = EDGES | FACES | selection::SKETCH_LINES;
/// What Align's From and To pick: model geometry, planes and the origin, and sketch points and
/// circles (a frame the bodies follow, #6257).
const ALIGN_PICKS: Accept = FACES | EDGES | selection::VERTICES | PLANES | selection::ORIGIN | selection::POINTS | CURVES;
const HOLE_TYPES: [&str; 3] = ["simple", "counterbore", "countersink"];
const HOLE_LABELS: [&str; 3] = ["Simple", "Counterbore", "Countersink"];

crate::dialog_descriptor::dialog_descriptors! {
    #[derive(Clone, Debug)]
    pub enum Kind {
        // Faces to remove, or a body for a closed hollow with none (#794).
        Shell("solid.shell", "SHELL", [("Faces/Body", FACES | BODIES, true)],
            FeatureKind::Shell { thickness, .. }) {
            thickness: String = "2 mm".into() => shown_expr(thickness, ValueKind::Length),
        } => json!({"thickness": thickness});
        // One planar face, raised into a dome of `height` along its outward normal (#19532).
        Dome("solid.dome", "DOME", [("Face", FACES, false)],
            FeatureKind::Dome { height, shape, reverse, .. }) {
            height: String = "5 mm".into() => shown_expr(height, ValueKind::Length),
            spherical: bool = false => *shape == DomeShape::Spherical,
            reverse: bool = false => *reverse,
        } => json!({"height": height, "shape": if *spherical { "spherical" } else { "elliptical" }, "reverse": reverse});
        Draft("solid.draft", "DRAFT", [("Faces", FACES, true), ("Neutral plane", PLANES | PLANAR_FACES, false)],
            FeatureKind::Draft { angle, .. }) {
            angle: String = "5 deg".into() => shown_expr(angle, ValueKind::Angle),
        } => json!({"angle": angle});
        // A point picked as well puts the plane through it instead of at the distance.
        OffsetPlane("construct.plane.offset", "OFFSET PLANE", [("Plane", PLANES | PLANAR_FACES, false), ("Through point", selection::VERTICES | selection::POINTS | selection::SNAP_POINTS, false)],
            FeatureKind::ConstructionPlane { plane: PlaneRef::Offset { distance, .. } }) {
            offset: String = "0 mm".into() => shown_expr(distance, ValueKind::Length),
        } => json!({"offset": offset});
        AnglePlane("construct.plane.at_angle", "PLANE AT ANGLE", [("Plane", PLANES | PLANAR_FACES, false), ("Axis", AXIS_PICKS, false)],
            FeatureKind::ConstructionPlane { plane: PlaneRef::AtAngle { angle, direction_only, through_axis, .. } }) {
            angle: String = "45 deg".into() => shown_expr(angle, ValueKind::Angle),
            direction_only: bool = false => *direction_only,
            // A new plane starts with it on (#6180), see `start`.
            through_axis: bool = false => *through_axis,
        } => json!({"angle": angle, "direction_only": direction_only});
        // With a reference plane, the plane touches where the face turns towards it (#8822); with
        // a point, where the point is, following it round a smooth side (#26900).
        TangentPlane("construct.plane.tangent", "TANGENT PLANE", [("Face", FACES, false), ("Reference plane", PLANES | PLANAR_FACES, false), ("At point", selection::VERTICES | selection::POINTS | selection::CONSTRUCTION_POINTS | selection::SNAP_POINTS, false)],
            FeatureKind::ConstructionPlane { plane: PlaneRef::Tangent { angle, .. } }) {
            angle: String = "0 deg".into() => angle.as_ref().map_or_else(|| "0 deg".to_string(), ToString::to_string),
        } => json!({"angle": angle});
        // Uniform and per-axis scaling keep independent drafts (#10782). The bodies
        // scale about the picked base point (a hole's or shaft's face: its round end's centre), else
        // the kept one, else their centre.
        Scale("solid.scale", "SCALE", [("Bodies", selection::BODY_OR_FEATURE, true), ("Base point", selection::VERTICES | selection::FACES | selection::POINTS | selection::EXTERNAL_POINTS | selection::ORIGIN, false)],
            FeatureKind::Scale { factor, factors, .. }) {
            factor: String = "2".into() => factor.to_string(),
            factor_x: String = "2".into() => factors.as_ref().map_or_else(|| factor.to_string(), |f| f[0].to_string()),
            per_axis: bool = false => factors.is_some(),
            factor_y: String = "2".into() => factors.as_ref().map_or_else(|| factor.to_string(), |f| f[1].to_string()),
            factor_z: String = "2".into() => factors.as_ref().map_or_else(|| factor.to_string(), |f| f[2].to_string()),
        } => if *per_axis { json!({"factors": [factor_x, factor_y, factor_z]}) } else { json!({"factor": factor}) };
        // `distance2` and `distance3` empty: the same as `distance` (#25827).
        VertexChamfer("solid.vertex_chamfer", "VERTEX CHAMFER", [("Vertices", selection::VERTICES, true)],
            FeatureKind::VertexChamfer { distance, distance2, distance3, .. }) {
            distance: String = "1 mm".into() => shown_expr(distance, ValueKind::Length),
            distance2: String = String::new() => distance2.as_ref().map(|e| shown_expr(e, ValueKind::Length)).unwrap_or_default(),
            distance3: String = String::new() => distance3.as_ref().map(|e| shown_expr(e, ValueKind::Length)).unwrap_or_default(),
        } => json!({"distance": distance});
        OffsetFaces("solid.offset_face", "OFFSET FACE", [("Faces", FACES, true)],
            FeatureKind::OffsetFace { distance, .. }) {
            distance: String = "2 mm".into() => shown_expr(distance, ValueKind::Length),
        } => json!({"distance": distance});
        Stock("solid.bounding_solid", "STOCK", [("Bodies (all if none)", selection::BODY_OR_FEATURE, true)],
            FeatureKind::BoundingSolid { margin, .. }) {
            margin: String = "2 mm".into() => shown_expr(margin, ValueKind::Length),
        } => json!({"margin": margin});
        Pipe("solid.pipe", "PIPE", [("Path", CURVES | EDGES, true)],
            FeatureKind::Pipe { diameter, wall, operation, .. }) {
            diameter: String = "5 mm".into() => shown_expr(diameter, ValueKind::Length),
            wall: String = String::new() => wall.as_deref().map(|e| shown_expr(e, ValueKind::Length)).unwrap_or_default(),
            // A pipe is a solid rod or a hollow tube: a tube has a wall (#18344).
            hollow: usize = 0 => usize::from(wall.is_some()),
            operation: usize = 0 => op_index(operation),
        } => json!({"diameter": diameter, "operation": OPS.get(*operation).copied().unwrap_or("new")});
        // A tool body carried along a path, a slide, a turn or a screw; the axis is one of the
        // world's, through the origin, in this window (the command takes any).
        SolidSweep("solid.solid_sweep", "SOLID SWEEP", [("Tool", BODIES, false), ("Path", CURVES, true)],
            FeatureKind::SolidSweep { motion, axis, origin, distance, angle, pitch, operation, .. }) {
            motion: usize = 0 => solid_sweep_motion_index(*motion),
            axis: usize = 2 => world_axis_index(solid_sweep_motion_index(*motion), axis, origin),
            distance: String = "10 mm".into() => distance.as_deref().map_or_else(|| "10 mm".into(), |e| shown_expr(e, ValueKind::Length)),
            angle: String = "90 deg".into() => angle.as_deref().map_or_else(|| "90 deg".into(), |e| shown_expr(e, ValueKind::Angle)),
            pitch: String = "5 mm".into() => pitch.as_deref().map_or_else(|| "5 mm".into(), |e| shown_expr(e, ValueKind::Length)),
            operation: usize = 0 => op_index(operation),
        } => json!({"operation": OPS.get(*operation).copied().unwrap_or("new")});
        // The offsets and the angle place the profiles on the face without editing the sketch
        // (#20386); each is left out of the command while its field is empty.
        Emboss("solid.emboss", "EMBOSS", [("Profiles", PROFILES, true), ("Target Face", FACES, false)],
            FeatureKind::Emboss { depth, deboss, offset_x, offset_y, angle, .. }) {
            depth: String = "1 mm".into() => shown_expr(depth, ValueKind::Length),
            deboss: bool = false => *deboss,
            offset_x: String = String::new() => offset_x.as_deref().map(|e| shown_expr(e, ValueKind::Length)).unwrap_or_default(),
            offset_y: String = String::new() => offset_y.as_deref().map(|e| shown_expr(e, ValueKind::Length)).unwrap_or_default(),
            angle: String = String::new() => angle.as_deref().map(|e| shown_expr(e, ValueKind::Angle)).unwrap_or_default(),
        } => json!({"depth": depth, "mode": if *deboss { "deboss" } else { "emboss" }});
        ; custom {
            /// Pick a plane or planar face; the sketch starts on it at once.
            Sketch,
            /// Parting Draft (#12626): the parting plane, the angle and the method
            /// (enlarge at the parting line, or shrink at the far ends); the body is the only one
            /// unless one is picked.
            PartingDraft { angle: String, enlarge: bool, split: bool, pos_name: String, neg_name: String },
            ScaleInk { strokes: Vec<Value>, factor: String },
            EditInk(crate::brush_3d::EditStroke),
            Extrude {
                distance: String,
                direction: usize,
                operation: usize,
                /// Into a body: cut; additions: join when a solid exists, otherwise new.
                /// until the user picks one.
                auto_op: bool,
                /// The direction from the picked side and the latched operation (#1257).
                smart: crate::smart_extrude::Smart,
                /// The other side's distance (two sides).
                distance2: String,
                /// Taper angle (empty or zero: none).
                taper: String,
                /// An explicitly authored zero taper is still a model parameter.
                taper_present: bool,
                /// The second side's taper angle (two sides; empty: the same as `taper`).
                taper2: String,
                /// Optional distance beyond the selected end object.
                to_offset: String,
                /// Offset from the selected start (empty: no offset).
                start: String,
                /// Keep Offset selected while its expression is being edited.
                offset_start: bool,
                /// Offset both sides symmetrically away from the sketch plane.
                symmetric_offset: bool,
                /// Extent type All (through everything) instead of a distance.
                all: bool,
                /// Two Sides: the second side's Extent Type is All.
                all2: bool,
                /// Two Sides: the distance beyond the second side's To Object face.
                to_offset2: String,
                /// Thin Extrude: a wall along the picked curves (or profiles' outlines).
                thin: bool,
                /// The wall thickness (inside, with Two Sides).
                wall: String,
                /// Wall location: an index into [`WALL_SIDES`].
                wall_side: usize,
                /// The thickness outside, with Two Sides.
                wall2: String,
            },
            Revolve {
                angle: String,
                operation: usize,
                /// An arbitrary stored line until the user deliberately picks a replacement.
                axis: Option<Value>,
            },
            Fillet {
                radius: String,
                chamfer: bool,
                chain: bool,
                /// Chamfer type: 0 equal distance, 1 two distances, 2 distance and angle; with the
                /// second distance, the angle and which face the first distance is on.
                ctype: usize,
                distance2: String,
                angle: String,
                flip: bool,
                /// A smooth-patch corner's setback along each edge, as typed; `None` until the
                /// user types one: the field then shows the command's own default (1.5 × the
                /// radius) as a length that follows the radius, and the command gets none.
                setback: Option<String>,
            },
            Mirror,
            /// Rectangular pattern of bodies: along one direction, optionally a second.
            PatternRect {
                count: String,
                spacing: String,
                count2: String,
                spacing2: String,
                /// Each direction's extent (first copy to last), for the distance types that
                /// take one (#8523); which type each direction has is `distance1` / `distance2`
                /// in the dialog's extra parameters.
                extent: String,
                extent2: String,
                /// Each direction's spacing list as typed, the gaps separated by semicolons
                /// (`10 mm; 20 mm; 30 mm`), for Quantity and List.
                list: String,
                list2: String,
            },
            /// Circular pattern of bodies around an axis.
            PatternCirc {
                count: String,
                angle: String,
            },
            /// Loft through profiles of different sketches, in pick order; `rail_fit` how its guide
            /// rails reshape the sections (an index into the sweep dialog's rail fits);
            /// `rail_type` what its rail rows pick (an index into the loft's rail types): guide
            /// rails, or the centerline the loft follows; `tip` how it closes at a sketch point among
            /// its profiles (0 pointed, 1 tangent: a dome).
            Loft {
                operation: usize,
                rail_fit: usize,
                rail_type: usize,
                tip: usize,
                /// How smoothly each end meets its section's extrusion (#20545), [first, last].
                continuity: [solidcraft_engine::kernel::Continuity; 2],
            },
            /// Sweep a profile along a path of sketch curves.
            Sweep {
                operation: usize,
                opts: crate::dialogs_sweep::SweepOpts,
            },
            /// Halfway between two planes or planar faces.
            Midplane,
            /// An imported mesh body rebuilt as editable faces (#3001).
            MeshConvert {
                tolerance: String,
                /// The index in [`MESH_CONVERT_METHODS`].
                method: usize,
                /// Repair the mesh before converting it (holes, doubled, flipped and stray facets).
                repair: bool,
            },
            /// A separate reduced copy of a mesh.
            MeshReduce {
                mode: usize,
                count: String,
                percentage: String,
            },
            /// A row of parallel planes through a mesh body, a fitted sketch on each, and the
            /// slabs between them when `extrude` (#2698). An empty `from` or `to` is left to the
            /// command: the body's reach along the plane's normal.
            MeshSectionStack {
                from: String,
                to: String,
                spacing: String,
                extrude: bool,
            },
            /// A construction axis, point or plane made from picks alone (#2474): input `i` is the
            /// command's parameter `keys[i]` (a list parameter takes everything picked into it),
            /// and `t` (along a path) when it takes one.
            Construct {
                command: &'static str,
                title: &'static str,
                keys: Vec<&'static str>,
                t: Option<String>,
                /// Point Along Path's Tangent chain (#26900); `None` for the other methods.
                chain: Option<bool>,
                /// Point At Edge And Plane's Other side (#33741), shown while the edge crosses the
                /// plane at two points; `None` for the other methods.
                other_side: Option<bool>,
            },
            /// Plane, Axis or Point (`construct.plane|axis|point`) while no method takes its picks;
            /// once one does, the dialog is that method's own (`dialogs_auto`).
            ConstructAuto { command: &'static str },
            /// A plane perpendicular to one selected path at a fractional distance.
            PathPlane {
                t: String,
                sketch: Option<u64>,
                /// An edge path brings the edges that continue it tangentially (#26900).
                chain: bool,
                /// The plane lies along the path, against the wall at a body's edge, instead of
                /// across it.
                lie_along: bool,
            },
            /// Split a body by a plane, a sketch line or a face. With a face: what of the tool body
            /// cuts, as `SPLIT_SHEETS` lists it (#9305).
            Split {
                sheet: usize,
                trim: bool,
            },
            /// A cosmetic thread on a cylindrical face.
            Thread {
                designation: String,
                length: String,
                /// The last automatic size; a different value is a manual override. Keep automatic
                /// features automatic when applying, even though their resolved size is visible.
                suggested: Option<String>,
                /// The picks used for the suggestion, so an unchanged dialog does no geometry work.
                of: Vec<Sel>,
                options: crate::dialogs_thread::Options,
                /// The side of the face picked (a shaft's or a hole's): the Class row offers its
                /// classes, and a hole lists the sizes a hole takes.
                side: crate::dialogs_thread::Side,
            },
            /// A rib (one wall along open curves) or a web (a wall per curve).
            Rib {
                web: bool,
                thickness: String,
                depth: String,
                flip: bool,
                /// Grow along the sketch normal rather than across the plane.
                normal: bool,
                /// Run the curves' open ends on to the body.
                extend: bool,
                /// Grow to both sides of the curves (or of the sketch plane).
                symmetric: bool,
            },
            /// Delete picked faces, optionally healing the gap left behind.
            DeleteFaces { heal: bool },
            ReplaceFace,
            /// Boundary Fill: the cells the tool bodies make (a point inside, a description, filled
            /// or not), found again when the tools change.
            BoundaryFill {
                operation: usize,
                cells: Vec<(Vec3, String, bool)>,
                of: Vec<Sel>,
                /// The design the cells were found in ([`measured_design`]).
                at: Option<(String, usize, u64)>,
            },
            /// Move bodies or component occurrences so a face or point meets another.
            Align {
                flip: bool,
                components: bool,
                /// Point-to-point: which of the world X, Y and Z axes take the offset.
                axes: [bool; 3],
                /// A turn about the target's direction after the move (blank: none).
                angle: String,
            },
            /// 3-2-1 scan datum alignment for a point cloud or mesh occurrence(s).
            ScanAlign(Box<crate::dialogs_scan_align::ScanAlignForm>),
            /// Remove bodies from here on in the timeline.
            Remove,
            /// Pattern bodies along a path of sketch curves. Orientation and Flip are kept in
            /// `extra` (`orientation`, `flip`), as the command takes them.
            PathPattern {
                count: String,
                spacing: String,
                /// The start point (empty: the path's start): a distance along the path, or with
                /// `fraction` a fraction of its length.
                start: String,
                start_fraction: String,
                fraction: bool,
            },
            /// Physical material (and with it the appearance) of bodies.
            Material {
                index: usize,
                /// Boxed like the other large dialog forms (`refs`, `placement`): with a card's schema 2
                /// draft it would make every dialog kind as large as this one.
                editor: Box<crate::material_editor::Editor>,
            },
            /// Section Analysis: cut the view by a plane, moved along its normal.
            Section {
                offset: String,
                flip: bool,
                /// Hatch the cut faces.
                hatch: bool,
                /// Add the plane to the section on show instead of replacing it.
                add: bool,
                /// Move this plane of the section, keeping the others (Edit on several planes).
                edit: Option<u64>,
                /// Turn of the plane about its own x, then its turned y axis ([`section_cut`]).
                rx: String,
                ry: String,
                /// Keep only a slab about the plane, `thickness` thick (both sides hidden).
                slice: bool,
                thickness: String,
            },
            /// Measure one or two picked items (vertices, edges, faces), or the spacing of several
            /// round ones: the result of the last measurement and the items it was for.
            Measure {
                /// Show an additional metric or inch readout without changing design units.
                dual_units: bool,
                /// Picks add up past two, to measure the spacing of round edges and holes along
                /// a row or round a bolt circle (#10170). Off, a third pick starts over.
                spacing: bool,
                result: Option<Value>,
                of: Vec<Sel>,
                /// The design `result` measured ([`measured_design`]).
                at: Option<(String, usize, u64)>,
                /// The measure chosen in the panel (centre, min or max); `None` follows the result's
                /// own default (centre where a round item gives one).
                show: Option<Shown>,
                /// Where the labels in the view were dragged to (#8510).
                labels: crate::canvas::MeasureLabels,
            },
            /// Distances, rotation direction and pivot in the displayed owner's world frame.
            TransformFace {
                translate: [String; 3],
                axis: usize,
                custom_axis: [String; 3],
                angle: String,
                explicit_pivot: bool,
                origin: [String; 3],
            },
            /// Move bodies by a distance along X, Y and Z.
            /// Move/Copy (see `dialogs_move`): the move type, X/Y/Z distances (Point to Position: the
            /// target), X/Y/Z angles (Free Move) and the angle (Rotate).
            Move {
                mode: usize,
                x: String,
                y: String,
                z: String,
                rx: String,
                ry: String,
                rz: String,
                angle: String,
            },
            Hole {
                diameter: String,
                depth: String,
                kind: usize,
                cb_diameter: String,
                cb_depth: String,
                cs_diameter: String,
                cs_angle: String,
                opts: HoleOpts,
            },
            Primitive {
                cmd: &'static str,
                fields: Vec<(&'static str, String)>,
                operation: usize,
                /// Where it goes: a picked point on a face or vertex, with the face's normal when the
                /// face is planar. `None` keeps the command's own placement (the origin, or the edited
                /// feature's).
                at: Option<(Vec3, Option<Vec3>)>,
                /// A Cylinder's reference edge distances on that face (`hole_refs`, #6380).
                refs: Box<crate::hole_refs::Refs>,
            },
            Combine {
                operation: usize,
                keep_tools: bool,
                /// A cut's offset: how far the tools grow before they cut (an expression).
                offset: String,
                /// With an offset: round the grown tools' convex edges.
                round_edges: bool,
                /// Only the faces picked in the Offset Faces input move, not every face.
                picked_faces: bool,
                /// With round edges: the rounds' radius (an expression); empty: the offset's.
                radius: String,
                /// The one tool placed against the target by assembly constraints (#23542).
                placement: Box<crate::dialogs_combine::PlacementForm>,
            },
            FingerJoint {
                count: String,
                clearance: String,
                inverted: bool,
                edge_offset: String,
            },
            EditParam {
                name: String,
                expr: String,
            },
            Rename {
                feature: u64,
                name: String,
            },
            RenameGroup {
                group: solidcraft_engine::doc::ids::ObjectId,
                name: String,
            },
            /// Delete a feature that others depend on.
            ConfirmDelete {
                features: Vec<u64>,
                /// Timeline folders deleted with the features.
                groups: Vec<solidcraft_engine::doc::ids::ObjectId>,
                with: Vec<String>,
                fail: Vec<String>,
            },
            /// Pick what the agent chat's next message is about (#2286): elements, features and bodies.
            /// OK hands the picks to the chat (`agent_chat::pick_done`); nothing is run.
            ChatContext,
            /// The selection fields of a plugin command's dialog (`plugin_menu`, by its dialog id):
            /// the viewport picks into them as into any dialog's inputs, while the plugin's own
            /// window draws them. No panel is drawn for it and nothing runs from it.
            PluginPick {
                dialog: u64,
            },
            /// Joints and components (`dialogs_assembly`).
            Assembly(crate::dialogs_assembly::Asm),
            /// Sheet metal (`dialogs_sheet`).
            Sheet(crate::dialogs_sheet::Sm),
            /// Surface tools and Split Face (`dialogs_surface`).
            Surface(crate::dialogs_surface::Surf),
            SaveMesh(crate::dialogs_save_mesh::SaveMesh),
            /// The Custom View Navigator panel (`view_gizmo`): the app's navigator, not the design.
            ViewNavigator(crate::view_gizmo::Form),
            UrdfExport(crate::dialogs_urdf::UrdfExport),
            /// File › Export SDF Model… (`dialogs_sdf`).
            SdfExport(crate::dialogs_sdf::SdfExport),
            StepExport {
                named_selections: bool,
            },
            Package(crate::dialogs_package::Package),
            ViewDxf {
                dashed: bool,
                tolerance: f64,
                /// Put the drawing's 0,0 on the model's origin instead of the camera target.
                zero_origin: bool,
            },
            /// Insert SVG / DXF: where the picked drawing goes (`dialogs_insert_drawing`).
            InsertDrawing(crate::dialogs_insert_drawing::Place),
            /// Insert Airfoil: how the picked section goes in (`dialogs_insert_airfoil`).
            InsertAirfoil(crate::dialogs_insert_airfoil::Airfoil),
            /// Insert Gear and Edit Gear (`dialogs_gear`).
            Gear(crate::dialogs_gear::Gear),
            /// Shaft Spline: a splined shaft, its hub or both (`dialogs_shaft_spline`).
            ShaftSpline(Box<crate::dialogs_shaft_spline::Spline>),
            /// Insert Design: how the picked design comes in (`dialogs_insert_design`).
            InsertDesign(crate::dialogs_insert_design::InsertDesign),
            /// Plastic features (`dialogs_plastic`).
            Plastic(crate::dialogs_plastic::Pl),
            /// Frame members (`dialogs_frame`).
            Frame(crate::dialogs_frame::Member),
            /// End caps on frame members (`dialogs_end_cap`).
            EndCap(crate::dialogs_end_cap::EndCap),
            /// Endplate Connector types (`dialogs_end_plate`).
            EndPlate(crate::dialogs_end_plate::EndPlate),
            /// Weld tool (`dialogs_weld`).
            Weld(Box<crate::dialogs_weld::WeldDialog>),
            /// Dogbone reliefs in inside corners (`dialogs_dogbone`).
            Dogbone(crate::dialogs_dogbone::Dogbone),
            /// Tab and Slot (`dialogs_tab_slot`).
            TabSlot(crate::dialogs_tab_slot::TabSlot),
            /// Living Hinge (`dialogs_living_hinge`).
            LivingHinge(crate::dialogs_living_hinge::LivingHinge),
            /// Cell Grid (`dialogs_cell_grid`).
            CellGrid(crate::dialogs_cell_grid::CellGrid),
            /// Rotate Member (`dialogs_rotate_member`).
            RotateMember(crate::dialogs_rotate_member::RotateMember),
            /// Trim/Extend of frame members (`dialogs_frame`).
            FrameTrim(crate::dialogs_frame::Trim),
            Gusset(crate::dialogs_gusset::Gusset),
            FramePlate(crate::dialogs_frame_plate::Plate),
            /// Capture Position (`dialogs_capture`).
            CapturePosition(crate::dialogs_capture::CapturePosition),
            /// Appearance (`dialogs_appearance`).
            Appearance(crate::dialogs_appearance::Ap),
            /// Contact sets, motion studies, exploded views, configurations (`dialogs_motion`).
            Motion(crate::dialogs_motion::Mo),
            /// Insert Part from the standard parts library (`dialogs_parts`).
            Part(crate::dialogs_parts::Pt),
            PartSize(crate::dialogs_part_size::Resize),
            /// Insert Pulley: a timing-belt pulley (`dialogs_pulley`).
            Pulley(crate::dialogs_pulley::Pulley),
            /// T-spline Surface: a flat grid of control points on a plane (`dialogs_tspline`).
            Tspline(crate::dialogs_tspline::Tspline),
            /// Edit a T-spline Surface's control net in the view (`tspline_edit`).
            TsplineEdit(Box<crate::tspline_edit::Edit>),
            /// Insert from an ordering code: a data-only generator package (`dialogs_generator`).
            Generator(crate::dialogs_generator::Gen),
            /// Add Note: a note at a point of the model, its text typed at the callout (`model_notes`).
            Note(crate::model_notes::Draft),
            /// Datum Feature and Feature Control Frame on the model (`model_gdt`).
            ModelGdt(Box<crate::model_gdt::Tool>),
            /// Edit Text: a sketch text's content and placement (`sketch_text`).
            Text(Box<crate::sketch_text::Tx>),
            TextMove(crate::sketch_text_move::TextMove),
            /// Sketch-space modify tools: scale and offset, and later fillet, chamfer, the patterns,
            /// mirror and move (`sketch_modify_ui`).
            SketchModify(crate::sketch_modify_ui::Mod),
            SketchIntersect {
                bodies: bool,
                projection_link: bool,
                construction: bool,
            },
            SketchProject {
                bodies: bool,
                projection_link: bool,
                construction: bool,
            },
        }
    }
}

/// The Single hole placement's input: places on planar faces. A pick on or near a sketch point
/// that lies on the face (a circle's centre) is taken at that point, as Multiple picks it.
/// Holes go on any face (flat or curved; the engine drills against the face's normal there).
pub(crate) const HOLE_FACES: Accept = PLANAR_FACES | FACES | selection::POINTS;

/// The Hole dialog's optional Target Bodies input (#25466): lets the user choose which bodies the
/// hole cuts instead of leaving the choice to the command's automatic scope.
fn hole_targets_input() -> SelInput {
    SelInput::new(targets::TARGETS, BODIES, true).tip("ui.hole_targets_tip")
}

/// The Single hole placement's inputs: the face, up to two reference edges (#37), and the optional
/// bodies to cut (#25466).
fn single_hole_inputs() -> Vec<SelInput> {
    let mut v = vec![SelInput::new("Face", HOLE_FACES, true)];
    v.extend(crate::hole_refs::inputs());
    v.push(hole_targets_input());
    v
}

/// The Multiple hole placement's inputs: sketch points and the optional bodies to cut (#25466).
fn multiple_hole_inputs() -> Vec<SelInput> {
    vec![SelInput::new("Points", selection::POINTS, true), hole_targets_input()]
}

/// The rest of the Hole dialog: placement, extents, tap type and drill point.
#[derive(Clone, Debug, PartialEq)]
pub struct HoleOpts {
    /// Placement at several sketch points instead of one face point.
    pub multiple: bool,
    /// Extents: through all instead of a distance.
    pub all: bool,
    /// Drill point: an angled tip instead of a flat bottom.
    pub angled: bool,
    pub tip_angle: String,
    /// Tap type: tapped (a cosmetic thread) instead of simple.
    pub tapped: bool,
    /// The tapped thread's designation, as the thread service reads it (the command's `thread`).
    pub thread: String,
    /// The tapped thread's series in the Series row: the designation's, and the one chosen last
    /// while a designation is being typed.
    pub thread_series: solidcraft_engine::doc::thread_forms::ThreadItem,
    /// Tap type: a clearance hole for a bolt (the command's `clearance` and `fit`, ISO 273).
    pub clearance: bool,
    /// The bolt size a clearance hole is for, as `clearance` takes it (`M4`).
    pub clearance_size: String,
    /// The clearance fit, an index into [`crate::dialogs_hole::CLEARANCE_FITS`].
    pub clearance_fit: usize,
    /// A clearance hole's diameter when it is not the table's for the size and fit (the
    /// command's `diameter`); none: the table's.
    pub clearance_diameter: Option<String>,
    pub(crate) clearance_drafts: std::collections::BTreeMap<(String, usize), String>,
    pub(crate) recess_drafts: crate::dialogs_hole::RecessDrafts,
    /// A clearance counterbore's cap screw head, an index into
    /// [`crate::dialogs_hole::SCREW_HEADS`] (the command's `head`); 0: none, typed by hand.
    pub head: usize,
    /// The head and bolt size the counterbore's diameter and depth were last filled for, so a
    /// new head or size fills them again and typed values stay otherwise.
    pub head_filled: Option<(usize, String)>,
    /// Custom nominal diameter and pitch being edited, separate from the saved designation.
    pub custom_thread: Option<Box<crate::dialogs_thread::HoleThreadDraft>>,
    /// The Custom series' rows of the tapped thread (its profile, diameter, pitch and a V's angle),
    /// which make its designation; none for another series. Boxed, so that the Hole dialog's
    /// [`Kind`] variant stays near its other variants' size.
    pub custom_rows: Option<Box<crate::dialogs_thread::CustomRows>>,
    /// The Single hole's reference edge distances (`hole_refs`, #37).
    pub refs: Box<crate::hole_refs::Refs>,
    /// Use the full useful cylindrical wall, independently of the drill extents.
    pub thread_full_depth: bool,
    pub thread_depth: String,
    /// The tapped thread's hand (right or left).
    pub hand: solidcraft_engine::doc::thread_forms::ThreadHand,
    /// The tapped thread cut into the wall, not only listed.
    pub modeled: bool,
    /// A modelled tapped thread's inner end, towards the bottom: square or a fade.
    pub ease_out: crate::dialogs_thread::Ease,
    /// A tapped hole's drill when it is not the thread service's for the size (the command's
    /// `diameter`); none: the service's.
    pub drill: Option<String>,
    /// The tapped thread's tolerance class (the command's `thread_class`), from its Class row: one
    /// of the internal classes the thread service gives the size.
    pub thread_class: Option<String>,
    /// User-entered drill diameters are specific to their thread designation.
    pub drill_overrides: std::collections::BTreeMap<String, String>,
    /// Counterbore: the thickness of each 3D-printing bridge layer below its floor; empty for none.
    pub bridge: String,
    /// Countersink: cylindrical access pocket depth above the cone; empty for none.
    pub head_clearance: String,
    /// The seat on the far side, where the hole comes out (#17908): an index into
    /// [`FAR_SEAT_LABELS`] (none, counterbore, countersink). Sent with Through All or To Object.
    pub far: usize,
    /// The far seat's diameter.
    pub far_diameter: String,
    /// The far counterbore's depth.
    pub far_depth: String,
    /// The far countersink's angle.
    pub far_angle: String,
}

/// The Hole window's choices for the seat on the far side (#17908).
pub(crate) const FAR_SEAT_LABELS: [&str; 3] = ["None", "Counterbore", "Countersink"];

impl Default for HoleOpts {
    fn default() -> Self {
        HoleOpts {
            multiple: false,
            all: false,
            angled: true,
            tip_angle: "118 deg".into(),
            tapped: false,
            thread: "M5".into(),
            thread_series: solidcraft_engine::doc::thread_forms::default_series(),
            clearance: false,
            clearance_size: "M4".into(),
            clearance_fit: crate::dialogs_hole::NORMAL_FIT,
            clearance_diameter: None,
            clearance_drafts: Default::default(),
            recess_drafts: Default::default(),
            head: 0,
            head_filled: None,
            custom_thread: None,
            custom_rows: None,
            refs: Default::default(),
            thread_full_depth: true,
            thread_depth: "10 mm".into(),
            hand: solidcraft_engine::doc::thread_forms::ThreadHand::Right,
            modeled: false,
            ease_out: crate::dialogs_thread::Ease::default(),
            drill: None,
            thread_class: None,
            drill_overrides: Default::default(),
            bridge: String::new(),
            head_clearance: String::new(),
            far: 0,
            far_diameter: "10 mm".into(),
            far_depth: "3 mm".into(),
            far_angle: "90 deg".into(),
        }
    }
}

#[derive(Clone, Debug)]
struct PatternDraft {
    kind: Kind,
    inputs: Vec<SelInput>,
    extra: Map<String, Value>,
}
#[derive(Clone, Debug)]
struct HolePlacementDraft {
    inputs: Vec<SelInput>,
    direction: Option<Value>,
}

/// The viewport picks before a command distributed them among its inputs (#32769).
/// A dialog may convert a face to a body, skip a pick or replace it during editing.
#[derive(Clone, Debug)]
struct Preselection {
    design: solidcraft_engine::plugin::DesignToken,
    history: u64,
    sketch: Option<u64>,
    all_bodies: bool,
    items: Vec<Sel>,
}

#[derive(Clone, Debug)]
pub struct Dialog {
    pub kind: Kind,
    /// Preview copies of the dialog share the original selection until Cancel or Apply.
    preselection: Option<std::sync::Arc<Preselection>>,
    /// Selection inputs, in order; clicks in the viewport go to the active one.
    pub inputs: Vec<SelInput>,
    pub active: usize,
    pub error: Option<String>,
    /// Editing an existing feature (its id, and the timeline marker to restore afterwards).
    pub editing: Option<(u64, Option<usize>)>,
    /// Hidden face-profile sources shown only for this editor's lifetime. Visibility itself is
    /// unchanged, so OK, Cancel, failed apply and replacing the dialog cannot leak an override.
    pub(crate) edit_source_bodies: Vec<String>,
    /// Values at the start of a face manipulator gesture, discarded when the drag ends.
    face_drag: Option<std::sync::Arc<transform_face::DragStart>>,
    /// A user pick or clear makes the profile selector explicit, even if all are reselected.
    pub profile_selection_changed: bool,
    /// The sketches whose profiles the user picked or cleared in this form: a feature's default
    /// pick (`drawn_material`) of such a sketch is saved as the profiles picked, even the same
    /// regions, and of any other kept, section by section in a loft (#33362).
    pub(crate) profiles_picked_in: std::collections::BTreeSet<u64>,
    /// The profiles the edited feature's default pick (`drawn_material`, #33362) takes, sorted,
    /// by sketch: worked out once when its editor opens, as the preview's commands compare the
    /// picks with them every frame.
    pub(crate) default_material: std::collections::BTreeMap<u64, Vec<usize>>,
    /// Give the on-canvas value box the keyboard (and select its text) on the next frame.
    pub focus: bool,
    /// Last focused value editor, shared by the form and its on-canvas value box.
    value_focus: Option<egui::Id>,
    /// Whether any widget held keyboard focus at the end of the previous frame.
    pub(crate) had_keyboard_focus: bool,
    /// A viewport press or click returns the keyboard after selection and canvas updates.
    pub(crate) restore_value_focus: bool,
    /// A pick field was clicked into and waits for its pick: a click in the view that picks
    /// nothing leaves the keyboard with it instead of giving it to the first value (#10428).
    pub(crate) awaiting_pick: bool,
    /// The note (a message id) a click that the waiting pick field does not take leaves under
    /// the form: what that field is for (#10428).
    pub(crate) pick_refused: Option<&'static str>,
    /// A right-click in the viewport asked for OK ([`right_click`]); taken on the next frame.
    pub(crate) confirm: bool,
    /// Folded to its header (the shared disclosure chevron).
    pub collapsed: bool,
    reset_scroll: bool,
    /// Transient display preference; never part of a command or a saved feature.
    pub preview_enabled: bool,
    /// Preserve Apply intent across asynchronous evaluation; never a command parameter.
    repeat_after_apply: bool,
    /// Parameters the dialog doesn't show but the command needs (kept when editing).
    pub extra: serde_json::Map<String, Value>,
    split_trim: split_trim::Draft,
    /// Picks retained by the inactive Geometry or Bodies mode of Project and Intersect.
    projection_alternate: Option<Box<SelInput>>,
    /// Retained while the active direction uses one angle.
    revolve_second_angle: Option<String>,
    mode_drafts: ModeDrafts,
    saved_section_draft: dense::SavedSectionDraft,
    pub(crate) boundary_groups: crate::boundary_curves::Groups,
    pub(crate) personal_presets: Option<Box<crate::tool_form::presets::PersonalState>>,
    pub(crate) standard_sheet_rules: Option<Box<crate::sheet_rule_library::PanelState>>,
    /// A spacing-and-extent option for each independent rectangular pattern direction.
    rect_copy_at_end: [Option<bool>; 2],
    pattern_drafts: std::collections::BTreeMap<usize, PatternDraft>,
    other_hole_placement: Option<HolePlacementDraft>,
    other_primitive_position: Option<[String; 3]>,
    /// What the inputs were when OK was refused: `error` stays only while they still are.
    pub refused: Option<Refused>,
    /// Create Sketch opened by a sketch tool's shortcut: that tool starts once the sketch is open.
    pub then_start: Option<&'static str>,
    /// Edges and faces picked in Fillet or Chamfer, before expanding chains or sheet corners.
    pub(crate) picked_edges: Vec<Sel>,
    /// This dialog's selection mode only. The feature saves ordinary edge picks.
    sheet_corners: bool,
    /// The saved edges of an edited Fillet or Chamfer that no longer exist, at the points they were
    /// picked at (#26245). They are not in `inputs[0]` and are never sent: the Edges list shows them
    /// first, in red, each removable, and OK asks to drop them before it applies.
    pub(crate) missing_edges: Vec<Vec3>,
    /// Whether `inputs[0]` currently includes the tangent chains of `picked_edges`.
    pub(crate) chain_applied: bool,
    /// A pattern's (or Align's) objects of each Object Type not shown now, by its index in the
    /// Object Type row, restored when it is chosen again.
    pub(crate) other_objects: [Vec<Sel>; 4],
    /// The placements a pattern's body objects make up whole, for its offer to pattern those
    /// components instead ([`crate::pattern_components`]).
    pub(crate) whole_components: Option<crate::pattern_components::WholeCache>,
    /// Whole pattern placements left out, stored independently of their displayed numbers.
    skipped_pattern_slots: Vec<PatternAddress>,
    /// Individual members left out of their pattern copies.
    skipped_pattern_members: Vec<PatternMember>,
    /// The pattern's temporary viewport selection mode.
    pattern_skip_selecting: bool,
    /// Keeps marker jobs attached to this editor, including while its dialog is cloned.
    pub(crate) pattern_marker_owner: std::sync::Arc<()>,
    /// The multi-pick input whose picked items are listed under it, each removable (#3683).
    pub(crate) listed: Option<usize>,
    /// The listed item (and its input) whose row is under the pointer: the view lights it as a
    /// hover (`viewport::list_hover`).
    pub(crate) list_hover: Option<(usize, Sel)>,
    /// The listed item (and its input) whose member or plate is under the pointer in the view:
    /// its row is lit and scrolled into sight (`viewport::preview_row_hover`).
    pub(crate) view_hover: Option<(usize, Sel)>,
    /// The listed item a plain click in the view picked again: kept, and its row lit and scrolled
    /// into sight until the pointer is on another row or item (`viewport::mark_picked_row`).
    pub(crate) marked: Option<(usize, Sel)>,
    /// Shell feedback is derived from the picks, never saved as additional face references.
    shell_chain: std::cell::RefCell<Option<ShellChain>>,
    /// The edges an Along Path's Tangent chain runs along, lit with its pick and never sent.
    path_chain: std::cell::RefCell<Option<PathChain>>,
    /// Whether the picks of Point At Edge And Plane cross at two points, read once per pick.
    two_crossings: Option<TwoCrossings>,
    /// Parting Draft's Split check ([`parting_draft_flat_back`]) for the picks it was worked out
    /// for: the row reads it on every repaint, and editing a placed feature it maps the plane
    /// through the placed world before the feature, too slow for each frame.
    pub(crate) parting_flat_back: std::cell::RefCell<Option<(String, bool)>>,
    pick_listing: std::cell::RefCell<Option<std::sync::Arc<pick_list::Listing>>>,
    /// An extrude Press Pull opened with nothing selected: its first pick may be a curved face or
    /// an edge, which reopens Press Pull on it (an offset or a fillet).
    pub press_pull: bool,
    /// The operation the window chooses by itself (#6901).
    pub op_auto: crate::op_auto::OpAuto,
    /// Plane, Axis or Point standing in for the method its picks call for: this dialog is that
    /// method's, and picks go to the tool, which chooses the method again (dialogs_auto).
    pub(crate) auto: Option<auto::Auto>,
    /// A construction plane's Reverse normal, or an axis's Reverse direction (#30164): sent as
    /// `reverse` with the method's command, whichever method the Type row or the picks choose.
    pub(crate) reverse: bool,
    /// Where the face that reopened this fillet or chamfer was clicked (Press Pull): its arrow
    /// sits on the edge nearest it. UI state only, never saved.
    pub(crate) anchor_hint: Option<Vec3>,
    /// The sketch an Extrude or Revolve works from: the open sketch it ended on its way to opening
    /// (#14128), or the one whose menu started it (#6940). It stays shown while this dialog is
    /// open, as an edited feature's sketch does, so its profiles can be picked even when an
    /// earlier feature uses the sketch and hides it. Apply keeps it for the next feature.
    pub(crate) started_from_sketch: Option<u64>,
    /// The sketch of the first profile picked in a new Extrude or Revolve (#27727). Unless its
    /// eye hides it, it stays shown while this dialog is open: after Apply a feature uses the
    /// sketch, and its other profiles are picked for the next one.
    pub(crate) picked_from_sketch: Option<u64>,
    /// Sketch used by the last Invert Profiles action, even when it left no profiles selected.
    /// Dialog-only state: never passed as a feature/command parameter.
    profile_invert_sketch: Option<u64>,
    /// New Sketch was pressed: the dialog waits while the sketch is drawn ([`crate::command_sketch`]).
    pub(crate) new_sketch: bool,
    /// Editing a surface feature saved before `stays_surface` whose result closed into a solid
    /// (#21969): the form offers Keep as Surface, which saves `stays_surface: true`.
    pub(crate) legacy_closed_sheet: bool,
    /// Its handle drags, for Undo and Redo while it is open (#22838).
    pub(crate) drag_undo: crate::dialog_drag_undo::DragUndo,
    /// Loft and Surface Loft: the shape handles the engine last gave and the one being dragged
    /// (#16528). UI state only, never saved or sent with a command.
    pub(crate) loft_shape: crate::loft_handles::LoftShape,
    /// Plane Along Path: the handle's grip as this frame draws it, so a press there drags the
    /// handle rather than navigating or picking, and where its position box last stood
    /// (#26900). UI state only, never saved or sent.
    pub(crate) path_plane_grip: Option<egui::Rect>,
    pub(crate) path_plane_box: Option<egui::Pos2>,
    /// Which opening of a dialog this is, new each time one opens: where it and its value box
    /// were dragged belongs to this opening only, so the next opens docked even on the very
    /// next frame (#22388).
    pub(crate) opened: u64,
    /// What the window put in its Target Bodies by itself ([`targets::sync`]). UI state only.
    pub(crate) auto_targets: AutoTargets,
}

/// A new [`Dialog::opened`].
fn next_opened() -> u64 {
    static OPENED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    OPENED.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[derive(Clone, Debug)]
struct ShellChain {
    revision: u64,
    picks: Vec<Sel>,
    faces: std::sync::Arc<[Sel]>,
}

/// [`Dialog::path_chain`] for one pick of one model.
#[derive(Clone, Debug)]
struct PathChain {
    revision: u64,
    pick: Sel,
    edges: std::sync::Arc<[Sel]>,
}

/// [`Dialog::two_crossings`] for the picks of one model.
#[derive(Clone, Debug)]
struct TwoCrossings {
    revision: u64,
    /// The point's component and where it is shown.
    component: (u64, solidcraft_engine::doc::Mat),
    picks: Value,
    found: bool,
}

/// Whether Point At Edge And Plane shows Other side: its edge crosses its plane at two points
/// (#33741). New picks with one crossing or none untick it; a reopened point keeps its saved
/// choice while its saved picks stay.
pub(crate) fn shows_other_side(app: &SolveApp, d: &mut Dialog) -> bool {
    if !matches!(d.kind, Kind::Construct { other_side: Some(_), .. }) {
        return false;
    }
    let Some((_, mut picks)) = feature_commands(app, d, false).ok().and_then(|commands| commands.into_iter().next()) else { return false };
    if let Some(picks) = picks.as_object_mut() {
        picks.remove("other_side");
    }
    let revision = app.session.revision;
    let s = &app.session;
    let own = d.editing.and_then(|(id, _)| s.doc.feature(id)).map_or(s.active_component, |f| f.component);
    let component = (own, feature_frame(s, own));
    let found = match &d.two_crossings {
        Some(kept) if kept.revision == revision && kept.component == component && kept.picks == picks => kept.found,
        _ => {
            let found = solidcraft_engine::cmd::point_has_other_side(s, &picks, own);
            d.two_crossings = Some(TwoCrossings { revision, component, picks, found });
            found
        }
    };
    let saved = ["edge", "plane"].iter().all(|key| d.extra.contains_key(*key));
    if !found
        && !saved
        && let Kind::Construct { other_side, .. } = &mut d.kind
    {
        *other_side = Some(false);
    }
    found
}

/// Pin the pre-edit model so Cancel never depends on the shared cache retaining it.
pub(crate) struct EditingState {
    pub(crate) source: Session,
    pub(crate) original: Session,
}

struct DialogComputation {
    session: Session,
    cmds: Vec<(String, Value)>,
    marker: Option<Option<usize>>,
    editing: Option<EditingState>,
}

impl DialogComputation {
    fn new(app: &SolveApp, d: &Dialog) -> Result<Self, String> {
        if app.file_load_holds() || app.file_picker_busy() {
            return Err("a file operation is in progress".into());
        }
        let cmds = apply_commands(app, d)?;
        let mut session = app.session.scratch();
        // The window's operation check already evaluated this Join (#6901).
        if let Some(joined) = app.op_check.joined_for(&cmds, app.session.revision) {
            session.prime(&joined);
        }
        // The live preview built these commands: OK takes its build of a round or chamfer and
        // runs only the check, which refuses what it refused before (#27101).
        if let Some(previewed) = app.preview.evaluated_for(&cmds, app.session.revision) {
            session.prime_also(previewed);
        }
        Ok(Self {
            session,
            cmds,
            marker: d.editing.map(|(_, marker)| marker),
            // The editor's pinned original is for a dialog that previews (as `open_feature_edit`
            // keeps it); one that no longer does (Modeled unticked) edits the design as it is.
            editing: d
                .editing
                .filter(|_| d.previews())
                .and(app.editing_state.as_ref())
                .map(|state| EditingState { source: state.source.scratch(), original: state.original.scratch() }),
        })
    }

    fn compute(self) -> Result<solidcraft_engine::ComputedCommands, String> {
        match self.editing {
            Some(state) => self.session.compute_editor_commands(&self.cmds, &state.source, state.original),
            None => self.session.compute_commands(&self.cmds, self.marker),
        }
        .map_err(|e| e.to_string())
    }
}

fn adopt_dialog(app: &mut SolveApp, mut prepared: solidcraft_engine::ComputedCommands, d: &Dialog) -> Result<(), String> {
    if app.file_load_holds() || app.file_picker_busy() {
        return Err("a file operation is in progress".into());
    }
    // Move/Copy with Capture All Positions runs `occurrence.move(..., capture: false)` followed by
    // `component.capture_position`: coalesce into one Undo step so one Undo restores the pre-move state.
    if matches!(d.kind, Kind::Move { .. }) {
        prepared.coalesce_undo("Move/Copy");
    } else if d.editing.is_none() && matches!(d.kind, Kind::Surface(crate::dialogs_surface::Surf::SplitFace { .. })) {
        prepared.coalesce_undo("Split Face");
    }
    let revision = app.session.revision;
    let replies = app.session.accept_commands(prepared).map_err(|e| e.to_string())?;
    // Before the replies, so a notice one of them raises keeps its own Undo.
    app.drop_stale_undo(revision);
    app.big_operation = true;
    let made = crate::hole_place::holes_made(&replies);
    for (id, reply) in replies {
        let stop = (id == "joint.drive").then(|| crate::dialogs_assembly::drive_stop(&reply)).flatten();
        // Offset Curve's deviation from the true offset (#22414): what the command measured.
        let offset = (id == crate::dialogs_offset_curve::COMMAND).then(|| crate::dialogs_offset_curve::status(&reply)).flatten();
        // The turns and pitch the helix made, which its end angle can round.
        let offset = offset.or_else(|| (id == crate::dialogs_helix::COMMAND).then(|| crate::dialogs_helix::status(&reply)).flatten());
        // What an edit has to say of its feature: an older loft that follows its rails from now on.
        // (One after the history marker is not built: the status of a finished command says that.)
        let edited = (id == "timeline.redefine" && reply["rolled_back"] != json!(true))
            .then(|| crate::tools::result_note(&reply).map(str::to_string))
            .flatten();
        app.command_completed(&id, Ok(reply))?;
        if let Some(why) = stop.or(offset).or(edited) {
            app.set_status(why, false);
        }
    }
    crate::hole_place::group_made(app, d, made);
    Ok(())
}

/// A complete feature transaction, evaluated without changing the displayed session.
pub struct Applying {
    pub(crate) done: std::sync::mpsc::Receiver<Result<solidcraft_engine::ComputedCommands, String>>,
    pub(crate) ready: Option<Result<solidcraft_engine::ComputedCommands, String>>,
    pub(crate) seen: bool,
    /// When OK was pressed (ms).
    pub(crate) started: f64,
    pub(crate) cmds: Vec<(String, Value)>,
    pub(crate) progress: std::sync::Arc<solidcraft_engine::doc::progress::Progress>,
    pub(crate) quality: solidcraft_engine::doc::display_quality::DisplayQuality,
}

impl Applying {
    fn finished(&mut self) -> Option<Result<solidcraft_engine::ComputedCommands, String>> {
        if !self.seen {
            self.seen = true;
            return None;
        }
        self.ready.take().or_else(|| match self.done.try_recv() {
            Ok(result) => Some(result),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err("feature computation ended without a result".into())),
        })
    }
}

impl Drop for Applying {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

#[cfg(test)]
thread_local! {
    /// The display quality another window in the process sets between this thread's window
    /// setting up its frame and adopting a result ([`other_window_draws_at`]).
    static OTHER_WINDOW_QUALITY: std::cell::Cell<Option<solidcraft_engine::doc::display_quality::DisplayQuality>> =
        const { std::cell::Cell::new(None) };
}

/// Until the returned guard is dropped, another window in the process sets the process-wide
/// display quality to `quality` in each of this thread's frames, after the frame's own setup and
/// before OK's result is adopted and the viewport keys and draws its scenes: what the other tests'
/// windows do on a busy test run.
#[cfg(test)]
pub(crate) fn other_window_draws_at(quality: solidcraft_engine::doc::display_quality::DisplayQuality) -> impl Drop {
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            OTHER_WINDOW_QUALITY.with(|q| q.set(None));
        }
    }
    OTHER_WINDOW_QUALITY.with(|q| q.set(Some(quality)));
    Restore
}

#[cfg(test)]
pub(crate) fn another_window_sets_quality() {
    if let Some(quality) = OTHER_WINDOW_QUALITY.with(std::cell::Cell::get) {
        solidcraft_engine::doc::display_quality::set_current(quality);
    }
}

/// How long OK waits before displaying its computing state.
pub const APPLY_AT_ONCE: std::time::Duration = std::time::Duration::from_millis(150);

fn display_quality(app: &SolveApp) -> solidcraft_engine::doc::display_quality::DisplayQuality {
    solidcraft_engine::doc::display_quality::DisplayQuality::parse(&app.preferences.display_quality).unwrap_or_default()
}

/// Whether OK computes the dialog's commands as one transaction, beside the window where it can:
/// a dialog with a live preview, several modelled threads at once, and a Section Stack, which
/// fits a sketch for every plane of the stack (seconds on a large scan) and has no preview.
fn computes_on_ok(d: &Dialog) -> bool {
    d.previews() || (matches!(d.kind, Kind::Thread { .. }) && sels(d, 0).len() > 1) || matches!(d.kind, Kind::MeshSectionStack { .. })
}

/// Desktop feature dialogs evaluate the entire command and its dependent suffix once; so does
/// any feature edit, with a live preview or without. Results wait until a later frame before
/// adoption, keeping the computing state visible. Convert Mesh and Reduce Mesh have no preview
/// but take seconds on a large mesh: computed on the window thread, the window froze until they
/// were done; beside it, the window goes on and Cancel stops them.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn begin_applying(app: &SolveApp, d: &Dialog) -> Option<Applying> {
    let wait = app.apply_off_thread?;
    if !computes_on_ok(d) && !matches!(d.kind, Kind::MeshReduce { .. } | Kind::MeshConvert { .. }) && d.editing.is_none() {
        return None;
    }
    let computation = DialogComputation::new(app, d).ok()?;
    let cmds = computation.cmds.clone();
    #[cfg(test)]
    let gate = app.apply_gate.clone();
    Some(start_applying(cmds, display_quality(app), crate::now_ms(), wait, move || {
        let result = computation.compute();
        #[cfg(test)]
        if let Some(gate) = gate {
            let _ = gate.lock().unwrap().recv();
        }
        result
    }))
}

#[cfg(not(target_arch = "wasm32"))]
fn start_applying(
    cmds: Vec<(String, Value)>,
    quality: solidcraft_engine::doc::display_quality::DisplayQuality,
    started: f64,
    wait: std::time::Duration,
    compute: impl FnOnce() -> Result<solidcraft_engine::ComputedCommands, String> + Send + 'static,
) -> Applying {
    let progress = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
    let watching = progress.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = std::thread::Builder::new().name("apply".into());
    // Editor replay and display warm-up share this worker. A rectangular pattern with cut
    // copies can exhaust the default Windows stack during OK.
    #[cfg(target_os = "windows")]
    let worker = worker.stack_size(8 * 1024 * 1024);
    let worker = worker.spawn(move || {
        let result = solidcraft_engine::doc::progress::watch(watching.clone(), || {
            let prepared = compute()?;
            if watching.is_cancelled() {
                return Err("feature computation cancelled".into());
            }
            prepared.warm_display(quality, || !watching.is_cancelled()).map_err(|e| e.to_string())?;
            if watching.is_cancelled() {
                return Err("feature computation cancelled".into());
            }
            Ok(prepared)
        });
        let _ = tx.send(result);
    });
    let ready = match worker {
        Err(error) => Some(Err(format!("could not start feature computation: {error}"))),
        Ok(_) => match rx.recv_timeout(wait) {
            Ok(result) => Some(result),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Some(Err("feature computation ended without a result".into())),
        },
    };
    Applying { done: rx, ready, seen: false, started, cmds, progress, quality }
}

#[cfg(not(target_arch = "wasm32"))]
fn warm_applying(app: &SolveApp, prepared: solidcraft_engine::ComputedCommands, cmds: Vec<(String, Value)>, started: f64) -> Option<Applying> {
    Some(start_applying(cmds, display_quality(app), started, std::time::Duration::ZERO, move || Ok(prepared)))
}

#[cfg(target_arch = "wasm32")]
fn warm_applying(_app: &SolveApp, _prepared: solidcraft_engine::ComputedCommands, _cmds: Vec<(String, Value)>, _started: f64) -> Option<Applying> {
    None
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn begin_applying(_app: &SolveApp, _d: &Dialog) -> Option<Applying> {
    None
}

/// The commands a dialog's inputs make (or why they make none), its picks, and the design's
/// revision (a parameter the commands name can change without changing them).
#[derive(Clone, Debug, PartialEq)]
pub struct Refused {
    commands: Result<Vec<(String, Value)>, String>,
    picks: Vec<SelInput>,
    revision: u64,
}

impl Refused {
    fn now(app: &SolveApp, d: &Dialog) -> Refused {
        Refused { commands: apply_commands(app, d), picks: d.inputs.clone(), revision: app.session.revision }
    }
}

/// Can a selection go into an input that accepts `a`? (Planar-ness is checked when picking.)
pub(crate) fn fits(a: Accept, s: &Sel) -> bool {
    match s {
        Sel::Profile { .. } => a & PROFILES != 0,
        Sel::Edge { .. } => a & EDGES != 0,
        Sel::Face { .. } => a & (FACES | PLANAR_FACES) != 0,
        Sel::Body { .. } => a & BODIES != 0,
        Sel::Plane { .. } => a & PLANES != 0,
        Sel::Axis { .. } => a & AXES != 0,
        Sel::ConstructionPoint { .. } => a & selection::CONSTRUCTION_POINTS != 0,
        Sel::SketchCurve { .. } => a & (AXES | CURVES | selection::SKETCH_LINES) != 0,
        Sel::ExternalSketchCurve { .. } => a & selection::SKETCH_LINES != 0,
        Sel::Vertex { .. } => a & selection::VERTICES != 0,
        Sel::PointCloudPoint { .. } => a & selection::CLOUD_POINTS != 0,
        Sel::Feature { .. } => a & selection::FEATURES != 0,
        // Sketch points go into a sketch command's own inputs (Entities, a base point), so a
        // box selection and a pre-selection reach them the way a click already does.
        Sel::SketchPoint { .. } => a & (selection::POINTS | selection::SKETCH_POINTS) != 0,
        Sel::ExternalSketchPoint { .. } => a & selection::EXTERNAL_POINTS != 0,
        // A point on another copy of a part: a joint's origin there.
        Sel::PlacedSketchPoint { .. } => a & selection::SNAP_POINTS != 0,
        Sel::Drawing { .. } | Sel::SketchMidpoint { .. } | Sel::SketchConstraint { .. } | Sel::Occurrence { .. } | Sel::JointOrigin { .. } => false,
    }
}

/// Feature forms that keep a saved whole-sketch selection until it is edited.
fn tracks_profile_selection(kind: &Kind) -> bool {
    matches!(kind, Kind::Extrude { .. } | Kind::Revolve { .. } | Kind::Emboss { .. } | Kind::Primitive { cmd: "solid.coil", .. })
}

impl Dialog {
    /// The command this dialog runs, whose icon and label its header shows.
    /// An Edit Feature form with a method chosen in its Type row (#30164): its rows take the
    /// picks, and keep what they saved, rather than the picks choosing the method again.
    fn rows_take_picks(&self) -> bool {
        self.editing.is_some() && self.auto.as_ref().is_some_and(auto::Auto::method_asked)
    }

    pub(crate) fn command(&self) -> Option<&'static str> {
        dense::command(&self.kind)
    }

    /// The value box that has, or last had, the keyboard.
    pub(crate) fn value_focus(&self) -> Option<egui::Id> {
        self.value_focus
    }

    /// Show why OK (or starting the sketch) was refused, for as long as the inputs stay as they are.
    pub(crate) fn refuse(&mut self, app: &SolveApp, error: String) {
        self.refused = Some(Refused::now(app, self));
        self.error = Some(error);
    }

    /// A dialog of `kind` with these inputs and every other field at its starting value: no picks
    /// taken yet beyond the inputs' own, no error, and not standing in for Plane, Axis or Point.
    pub(crate) fn new(kind: Kind, inputs: Vec<SelInput>) -> Dialog {
        let chain_applied = matches!(kind, Kind::Fillet { chain: true, .. });
        Dialog {
            kind,
            inputs,
            active: 0,
            error: None,
            editing: None,
            edit_source_bodies: Vec::new(),
            face_drag: None,
            profile_selection_changed: false,
            profiles_picked_in: Default::default(),
            default_material: Default::default(),
            focus: true,
            value_focus: None,
            had_keyboard_focus: false,
            restore_value_focus: false,
            awaiting_pick: false,
            pick_refused: None,
            confirm: false,
            collapsed: false,
            reset_scroll: true,
            preview_enabled: true,
            repeat_after_apply: false,
            preselection: None,
            extra: serde_json::Map::new(),
            split_trim: Default::default(),
            projection_alternate: None,
            revolve_second_angle: None,
            mode_drafts: ModeDrafts::default(),
            saved_section_draft: Default::default(),
            boundary_groups: Default::default(),
            personal_presets: None,
            standard_sheet_rules: None,
            rect_copy_at_end: [None; 2],
            pattern_drafts: Default::default(),
            other_hole_placement: None,
            other_primitive_position: None,
            refused: None,
            then_start: None,
            picked_edges: Vec::new(),
            sheet_corners: false,
            missing_edges: Vec::new(),
            chain_applied,
            other_objects: Default::default(),
            whole_components: None,
            skipped_pattern_slots: Vec::new(),
            skipped_pattern_members: Vec::new(),
            pattern_skip_selecting: false,
            pattern_marker_owner: std::sync::Arc::new(()),
            listed: None,
            list_hover: None,
            view_hover: None,
            marked: None,
            shell_chain: Default::default(),
            path_chain: Default::default(),
            two_crossings: None,
            parting_flat_back: Default::default(),
            pick_listing: Default::default(),
            press_pull: false,
            op_auto: Default::default(),
            anchor_hint: None,
            started_from_sketch: None,
            picked_from_sketch: None,
            profile_invert_sketch: None,
            auto: None,
            reverse: false,
            auto_targets: AutoTargets::default(),
            new_sketch: false,
            legacy_closed_sheet: false,
            drag_undo: Default::default(),
            loft_shape: Default::default(),
            path_plane_grip: None,
            path_plane_box: None,
            opened: next_opened(),
        }
    }

    /// The picker for a pill in the agent chat's message: elements, features and bodies.
    pub fn chat_context() -> Dialog {
        let inputs = vec![
            SelInput::new("Elements", FACES | EDGES | selection::VERTICES, true),
            SelInput::new("Features", selection::FEATURES, true),
            SelInput::new("Bodies", BODIES, true),
        ];
        Dialog::new(Kind::ChatContext, inputs)
    }

    /// A component picked in the browser is not a body selection. A command that takes bodies,
    /// Move/Copy included, still starts with that component's bodies. New Component takes none
    /// from the design's own row: that row stands for every body of the design, those of other
    /// components too, which OK would move into the new component (#31308).
    fn take_component_bodies(app: &SolveApp, d: &mut Dialog) {
        if app.tree.picked_components.is_empty() {
            return;
        }
        let new_component = matches!(d.kind, Kind::Assembly(crate::dialogs_assembly::Asm::NewComponent { .. }));
        let mut names = Vec::new();
        for id in &app.tree.picked_components {
            if new_component && *id == 0 {
                continue;
            }
            for name in crate::browser::bodies_of_component(app, *id) {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        let Some(inp) = d.inputs.iter_mut().find(|i| takes_only_bodies(i) && i.label != targets::TARGETS && (i.multi || i.items.is_empty())) else {
            return;
        };
        for name in names {
            let body = Sel::Body { name };
            if !inp.multi {
                if inp.items.is_empty() {
                    inp.items.push(body);
                }
                break;
            }
            if !inp.items.contains(&body) {
                inp.items.push(body);
            }
        }
    }

    /// The dialog a toolbar click on command `id` opens, filled from the current selection where
    /// its inputs take it; Plane, Axis and Point open as the method their picks call for
    /// (`dialogs_auto`). `None` for a command that has no dialog.
    pub fn for_command(app: &SolveApp, id: &str) -> Option<Dialog> {
        let s = &app.session;
        let has_bodies = !crate::open_meshing::session_world(s).bodies.is_empty();
        let mut d = match id {
            crate::brush_3d::EDIT => {
                let edit = crate::brush_3d::EditStroke::selected(app)?;
                return Some(Dialog::new(Kind::EditInk(edit), vec![]));
            }
            crate::brush_3d::SCALE => {
                let strokes = crate::brush_3d::selected_strokes(app)?;
                return Some(Dialog::new(Kind::ScaleInk { strokes, factor: "2".into() }, vec![]));
            }
            "sketch.create" => Dialog::new(Kind::Sketch, vec![SelInput::new("Plane", PLANES | PLANAR_FACES, false)]),
            "solid.parting_draft" => {
                let mut d = Dialog::new(
                    Kind::PartingDraft { angle: "3 deg".into(), enlarge: true, split: false, pos_name: String::new(), neg_name: String::new() },
                    vec![
                        SelInput::new("Parting plane", PLANES | PLANAR_FACES, false).tip("ui.parting_draft.plane_tip"),
                        SelInput::new("Body", BODIES, false).tip("ui.parting_draft.body_tip"),
                        SelInput::new("Keep undrafted", FACES, true).tip("ui.parting_draft.keep_tip"),
                    ],
                );
                // The draft takes the only body when none is named: show it.
                let st = s.model.state();
                if let ([only], Some(inp)) = (st.bodies.as_slice(), d.inputs.get_mut(1)) {
                    inp.items = vec![Sel::Body { name: only.name.clone() }];
                }
                d
            }
            "sketch.intersect" => {
                let bodies = s.selection.iter().any(|sel| matches!(sel, Sel::Body { .. }));
                let construction = s.project_construction || crate::sketch_palette::mode(app) == 1;
                Dialog::new(
                    Kind::SketchIntersect { bodies, projection_link: true, construction },
                    vec![SelInput::new("ui.sketch_intersect_geometry", if bodies { BODIES } else { INTERSECT_GEOMETRY }, true).other_sketches()],
                )
            }
            "sketch.project" => {
                let bodies = s.selection.iter().any(|sel| matches!(sel, Sel::Body { .. }));
                let construction = s.project_construction || crate::sketch_palette::mode(app) == 1;
                Dialog::new(
                    Kind::SketchProject { bodies, projection_link: true, construction },
                    vec![if bodies {
                        SelInput::new("ui.sketch_project_geometry", BODIES, true).other_sketches()
                    } else {
                        SelInput::new("ui.sketch_project_geometry", PROJECT_GEOMETRY, true).chains().other_sketches()
                    }],
                )
            }
            "solid.extrude" => Dialog::new(
                Kind::Extrude {
                    distance: extrude_start_distance(app),
                    direction: 0,
                    operation: usize::from(has_bodies),
                    auto_op: true,
                    smart: crate::smart_extrude::Smart { auto_to_object: app.preferences.extrude_auto_to_object, ..Default::default() },
                    distance2: crate::length_input::default(&s.doc, "10"),
                    taper: "0°".into(),
                    taper_present: false,
                    taper2: String::new(),
                    to_offset: String::new(),
                    start: String::new(),
                    offset_start: false,
                    symmetric_offset: false,
                    all: false,
                    all2: false,
                    to_offset2: String::new(),
                    thin: false,
                    wall: length_default(s, "2"),
                    wall_side: 0,
                    wall2: length_default(s, "1"),
                },
                vec![SelInput::new("Profiles", EXTRUDE_ACCEPT, true)],
            )
            .named(s.doc.unique_name("Extrude")),
            "solid.revolve" => Dialog::new(
                Kind::Revolve { angle: "360 deg".into(), operation: 0, axis: None },
                vec![SelInput::new("Profile", PROFILES | PLANAR_FACES, true), SelInput::new("Axis", AXIS_PICKS, false)],
            ),
            "solid.fillet" => Dialog::new(fillet_kind(&fillet_radius_default(app), false), vec![SelInput::new("Edges", EDGES | FACES, true)]),
            "solid.chamfer" => Dialog::new(fillet_kind(&length_default(s, "1"), true), vec![SelInput::new("Edges", EDGES | FACES, true)]),
            "solid.vertex_chamfer" => {
                let (kind, inputs) = Kind::simple_start(id)?;
                Dialog::new(crate::length_input::defaults(&s.doc, kind), inputs)
            }
            "solid.finger_joint" => Dialog::new(
                Kind::FingerJoint { count: "3".into(), clearance: length_default(s, "0"), inverted: false, edge_offset: length_default(s, "0") },
                vec![SelInput::new("ui.finger_joint_bodies", BODIES, true)],
            ),
            // The path is a sketch's curves or a body's edges, with Tangent Chain (#16084).
            "solid.pipe" => {
                let (kind, inputs) = Kind::simple_start(id)?;
                Dialog::new(crate::length_input::defaults(&s.doc, kind), inputs.into_iter().map(SelInput::chains).collect())
            }
            "solid.shell" => {
                let (kind, inputs) = Kind::simple_start(id)?;
                let mut d = Dialog::new(crate::length_input::defaults(&s.doc, kind), inputs);
                // Faces joined smoothly to the picked ones too.
                d.extra.insert("tangent_chain".into(), json!(true));
                d
            }
            "solid.mirror" => {
                Dialog::new(Kind::Mirror, vec![SelInput::new("Objects", BODIES, true), SelInput::new("Mirror Plane", PLANES | PLANAR_FACES, false)])
            }
            "solid.rib" | "solid.web" => Dialog::new(
                Kind::Rib {
                    web: id == "solid.web",
                    thickness: length_default(s, "2"),
                    depth: String::new(),
                    flip: false,
                    normal: false,
                    extend: false,
                    symmetric: false,
                },
                vec![SelInput::new("Curves", CURVES, true)],
            ),
            "solid.replace_face" => Dialog::new(
                Kind::ReplaceFace,
                vec![SelInput::new("Faces", PLANAR_FACES, true), SelInput::new("Target", PLANES | PLANAR_FACES, false)],
            ),
            "face.delete" => Dialog::new(Kind::DeleteFaces { heal: true }, vec![SelInput::new("Faces", FACES, true)]),
            "solid.boundary_fill" => Dialog::new(
                Kind::BoundaryFill { operation: 0, cells: Vec::new(), of: Vec::new(), at: None },
                vec![SelInput::new("Tools", FILL_TOOLS, true)],
            ),
            "solid.align" | "occurrence.align" => {
                // Align on the Assemble Mode tab (`occurrence.align`) places components. With none
                // picked it starts at From: the component is then the one holding the From pick
                // (`align_components`), so a face on the part, then a face on the target, is enough.
                let components = id == "occurrence.align" || s.selection.iter().any(|x| matches!(x, Sel::Occurrence { .. }));
                // Anything selected first becomes the Components pick, as for Align from the model.
                let picked = !s.selection.is_empty();
                let objects_tip = crate::dialogs_align::objects_tip(components);
                // Bodies also take sketch points and circles: a frame the bodies follow (#6257).
                let picks = if components { FACES | EDGES | selection::VERTICES | PLANES | selection::ORIGIN } else { ALIGN_PICKS };
                // From the Assemble Mode tab the picks are the model's own faces, edges and corners,
                // so a click on a face takes the face (flush and facing), not a snap point near it.
                let picks = if id == "occurrence.align" { picks } else { picks | selection::SNAP_POINTS };
                let mut d = Dialog::new(
                    Kind::Align { flip: false, components, axes: [true; 3], angle: String::new() },
                    vec![
                        SelInput::new(
                            if components { "Components" } else { "Bodies" },
                            if components { BODIES } else { selection::BODY_OR_FEATURE },
                            true,
                        )
                        .tip(objects_tip),
                        SelInput::new("From", picks, false),
                        SelInput::new("To", picks, false),
                    ],
                );
                if components && !picked {
                    d.active = 1;
                }
                d
            }
            "scan.align" => crate::dialogs_scan_align::start(s),
            "solid.remove" => Dialog::new(Kind::Remove, vec![SelInput::new("Bodies", selection::BODY_OR_FEATURE, true)]),
            "solid.pattern.path" => Dialog::new(
                Kind::PathPattern {
                    count: "4".into(),
                    spacing: length_default(s, "20"),
                    start: String::new(),
                    start_fraction: String::new(),
                    fraction: false,
                },
                path_pattern_inputs(),
            ),
            "mesh.convert" => Dialog::new(
                Kind::MeshConvert { tolerance: crate::length_input::model(&s.doc, 0.05), method: 0, repair: false },
                vec![SelInput::new("Mesh body", BODIES, false)],
            ),
            "mesh.reduce" => Dialog::new(
                Kind::MeshReduce { mode: 0, count: String::new(), percentage: "50".into() },
                vec![SelInput::new("Mesh body", BODIES, false)],
            ),
            "mesh.section_stack" => Dialog::new(
                Kind::MeshSectionStack { from: String::new(), to: String::new(), spacing: length_default(s, "1"), extrude: false },
                vec![SelInput::new("Mesh body", BODIES, false), SelInput::new("Plane", PLANES | PLANAR_FACES, false)],
            ),
            // Plane, Axis and Point open as the method their picks call for (`dialogs_auto`).
            _ if solidcraft_engine::cmd::is_construct_tool(id) => return auto::start(app, id),
            "construct.plane.midplane" => Dialog::new(
                Kind::Midplane,
                vec![SelInput::new("First plane", PLANES | PLANAR_FACES, false), SelInput::new("Second plane", PLANES | PLANAR_FACES, false)],
            ),
            // Its Plane may stay empty: a straight edge or sketch line alone places the plane (#17274).
            "construct.plane.at_angle" => {
                let (kind, mut inputs) = Kind::simple_start(id)?;
                if let Some(plane) = inputs.first_mut() {
                    plane.tip = Some("dialog.angle_plane_base_tip");
                }
                Dialog::new(crate::length_input::defaults(&s.doc, kind), inputs)
            }
            id if construct_picks(id).is_some() => {
                let (command, title, picks) = construct_picks(id)?;
                let inputs = picks.iter().map(|(label, accept, _, many)| SelInput::new(label, *accept, *many)).collect();
                let keys = picks.iter().map(|(_, _, key, _)| *key).collect();
                let along = command == "construct.point.along_path";
                let t = along.then(|| "0.5".to_string());
                let chain = along.then_some(false);
                let other_side = (command == "construct.point.edge_plane").then_some(false);
                Dialog::new(Kind::Construct { command, title, keys, t, chain, other_side }, inputs)
            }
            "construct.plane.along_path" => Dialog::new(
                Kind::PathPlane { t: "0.5".into(), sketch: None, chain: false, lie_along: false },
                vec![SelInput::new("Path", CURVES | EDGES, false)],
            ),
            "solid.split_body" => Dialog::new(
                Kind::Split { sheet: 0, trim: false },
                vec![SelInput::new("Body to split", BODIES, false), split_trim::plane_input(false)],
            ),
            "solid.thread" => Dialog::new(
                Kind::Thread {
                    designation: String::new(),
                    length: String::new(),
                    suggested: None,
                    of: Vec::new(),
                    options: Default::default(),
                    side: Default::default(),
                },
                crate::dialogs_thread::inputs(),
            ),
            "material.assign" => {
                Dialog::new(Kind::Material { index: usize::MAX, editor: Default::default() }, vec![SelInput::new("Bodies", BODIES, true)])
            }
            "inspect.section" => Dialog::new(
                Kind::Section {
                    offset: length_default(s, "0"),
                    flip: false,
                    hatch: true,
                    add: true,
                    edit: None,
                    rx: "0 deg".into(),
                    ry: "0 deg".into(),
                    slice: false,
                    thickness: length_default(s, "0"),
                },
                vec![SelInput::new("Plane", PLANES | PLANAR_FACES, false)],
            ),
            "inspect.measure" => Dialog::new(
                Kind::Measure { dual_units: false, spacing: false, result: None, of: Vec::new(), at: None, show: None, labels: Default::default() },
                vec![SelInput::new(
                    "Items",
                    FACES
                        | EDGES
                        | selection::VERTICES
                        | CURVES
                        | selection::POINTS
                        | PROFILES
                        | selection::SKETCH_LINES
                        | selection::EXTERNAL_POINTS
                        | PLANES
                        | AXES
                        | selection::CONSTRUCTION_POINTS
                        | selection::ORIGIN
                        | selection::SNAP_POINTS
                        | selection::CLOUD_POINTS,
                    true,
                )],
            ),
            "solid.pattern.rectangular" => Dialog::new(
                Kind::PatternRect {
                    count: "3".into(),
                    spacing: length_default(s, "20"),
                    count2: "1".into(),
                    spacing2: length_default(s, "20"),
                    extent: length_default(s, "100"),
                    extent2: length_default(s, "100"),
                    list: default_spacing_list(s),
                    list2: default_spacing_list(s),
                },
                vec![
                    SelInput::new("Objects", BODIES, true),
                    SelInput::new("Direction", AXES | EDGES, false),
                    SelInput::new("Direction 2", AXES | EDGES, false),
                ],
            ),
            "solid.pattern.circular" => Dialog::new(
                Kind::PatternCirc { count: "6".into(), angle: "360 deg".into() },
                vec![SelInput::new("Objects", BODIES, true), SelInput::new("Axis", AXIS_PICKS, false)],
            ),
            "solid.loft" => Dialog::new(
                Kind::Loft {
                    operation: usize::from(has_bodies),
                    rail_fit: 0,
                    rail_type: 0,
                    tip: 0,
                    continuity: [solidcraft_engine::kernel::Continuity::G0; 2],
                },
                {
                    let [rail, rail2] = crate::dialogs_sweep::rail_inputs();
                    vec![SelInput::new("Profiles", PROFILES | PLANAR_FACES | selection::POINTS, true), rail, rail2]
                },
            ),
            "solid.sweep" => Dialog::new(Kind::Sweep { operation: usize::from(has_bodies), opts: crate::dialogs_sweep::SweepOpts::default() }, {
                let [rail, rail2] = crate::dialogs_sweep::rail_inputs();
                vec![
                    SelInput::new("Profile", PROFILES | PLANAR_FACES, true),
                    SelInput::new("Path", CURVES | EDGES, true).chains(),
                    crate::dialogs_sweep::direction_input(),
                    rail,
                    rail2,
                ]
            }),
            "solid.move" => Dialog::new(crate::dialogs_move::kind(0, &s.doc), crate::dialogs_move::inputs(0)),
            "solid.transform_face" => transform_face::start(s),
            "solid.hole" => Dialog::new(hole_defaults(s), single_hole_inputs()),
            "solid.box" => Dialog::new(
                Kind::Primitive {
                    cmd: "solid.box",
                    fields: vec![("length", length_default(s, "20")), ("width", length_default(s, "20")), ("height", length_default(s, "20"))],
                    operation: 0,
                    at: None,
                    refs: Default::default(),
                },
                crate::primitive_placement::inputs("solid.box"),
            ),
            "solid.cylinder" => Dialog::new(
                Kind::Primitive {
                    cmd: "solid.cylinder",
                    fields: vec![("diameter", length_default(s, "20")), ("height", length_default(s, "20"))],
                    operation: 0,
                    at: None,
                    refs: Default::default(),
                },
                crate::hole_refs::cylinder_inputs("solid.cylinder"),
            ),
            "solid.sphere" => Dialog::new(
                Kind::Primitive {
                    cmd: "solid.sphere",
                    fields: vec![("diameter", length_default(s, "20"))],
                    operation: 0,
                    at: None,
                    refs: Default::default(),
                },
                crate::primitive_placement::inputs("solid.sphere"),
            ),
            "solid.torus" => Dialog::new(
                Kind::Primitive {
                    cmd: "solid.torus",
                    fields: vec![("major", length_default(s, "20")), ("minor", length_default(s, "5"))],
                    operation: 0,
                    at: None,
                    refs: Default::default(),
                },
                crate::primitive_placement::inputs("solid.torus"),
            ),
            "solid.cone" => Dialog::new(
                Kind::Primitive {
                    cmd: "solid.cone",
                    fields: vec![
                        ("diameter", length_default(s, "20")),
                        ("top_diameter", length_default(s, "0")),
                        ("height", length_default(s, "20")),
                    ],
                    operation: 0,
                    at: None,
                    refs: Default::default(),
                },
                crate::hole_refs::cylinder_inputs("solid.cone"),
            ),
            "solid.wedge" => Dialog::new(
                Kind::Primitive {
                    cmd: "solid.wedge",
                    fields: vec![
                        ("length", length_default(s, "20")),
                        ("width", length_default(s, "20")),
                        ("height", length_default(s, "20")),
                        ("top_x_min", length_default(s, "0")),
                        ("top_x_max", length_default(s, "20")),
                        ("top_z_min", length_default(s, "0")),
                        ("top_z_max", length_default(s, "0")),
                    ],
                    operation: 0,
                    at: None,
                    refs: Default::default(),
                },
                crate::primitive_placement::inputs("solid.wedge"),
            ),
            "solid.coil" => Dialog::new(
                Kind::Primitive {
                    cmd: "solid.coil",
                    fields: vec![
                        ("diameter", length_default(s, "40")),
                        ("revolutions", "4".into()),
                        ("pitch", length_default(s, "8")),
                        ("section_size", length_default(s, "3")),
                    ],
                    operation: 0,
                    at: None,
                    refs: Default::default(),
                },
                vec![SelInput::new("Profile", PROFILES | PLANES, false), SelInput::new("Axis", AXIS_PICKS, false)],
            ),
            "solid.combine" => Dialog::new(
                Kind::Combine {
                    operation: 1,
                    keep_tools: false,
                    offset: "0 mm".into(),
                    round_edges: false,
                    picked_faces: false,
                    radius: String::new(),
                    placement: Default::default(),
                },
                vec![SelInput::new("Target Body", BODIES, false), SelInput::new("Tool Bodies", selection::BODY_OR_FEATURE, true)],
            ),
            _ => {
                let (kind, inputs) = Kind::simple_start(id)
                    .map(|(kind, inputs)| (crate::length_input::defaults(&s.doc, kind), inputs))
                    .or_else(|| crate::dialogs_assembly::start(app, id))
                    .or_else(|| crate::dialogs_sheet::start(app, id))
                    .or_else(|| crate::dialogs_surface::start(app, id))
                    .or_else(|| crate::dialogs_save_mesh::start(app, id))
                    .or_else(|| crate::dialogs_view_dxf::start(app, id))
                    .or_else(|| crate::view_gizmo::start(app, id))
                    .or_else(|| crate::dialogs_plastic::start(app, id))
                    .or_else(|| crate::dialogs_frame::start(app, id))
                    .or_else(|| crate::dialogs_shaft_spline::start(app, id))
                    .or_else(|| crate::dialogs_end_cap::start(app, id))
                    .or_else(|| crate::dialogs_end_plate::start(app, id))
                    .or_else(|| crate::dialogs_weld::start(app, id))
                    .or_else(|| crate::dialogs_dogbone::start(app, id))
                    .or_else(|| crate::dialogs_tab_slot::start(app, id))
                    .or_else(|| crate::dialogs_cell_grid::start(app, id))
                    .or_else(|| crate::dialogs_living_hinge::start(app, id))
                    .or_else(|| crate::dialogs_rotate_member::start(app, id))
                    .or_else(|| crate::dialogs_gusset::start(app, id))
                    .or_else(|| crate::dialogs_frame_plate::start(app, id))
                    .or_else(|| crate::dialogs_appearance::start(app, id))
                    .or_else(|| crate::dialogs_motion::start(app, id))
                    .or_else(|| crate::dialogs_parts::start(app, id))
                    .or_else(|| crate::dialogs_part_size::start(app, id))
                    .or_else(|| crate::dialogs_gear::start(app, id))
                    .or_else(|| crate::dialogs_pulley::start(app, id))
                    .or_else(|| crate::dialogs_tspline::start(app, id))
                    .or_else(|| crate::dialogs_generator::start(app, id))
                    .or_else(|| crate::model_notes::start(app, id))
                    .or_else(|| crate::model_gdt::start(app, id))
                    .or_else(|| crate::sketch_text::start(app, id))
                    .or_else(|| crate::sketch_text_move::start(app, id))
                    .or_else(|| crate::sketch_modify_ui::start(app, id))?;
                Dialog::new(kind, inputs)
            }
        };
        recall(app, &mut d);
        if matches!(d.kind, Kind::Extrude { thin: true, .. }) {
            set_thin(&mut d.inputs, true);
        }
        crate::op_auto::start_new_body(app, &mut d);
        // Patterns of features picked in the timeline: the objects are features. Construction
        // planes, axes and points stand for their geometry (e.g. a mirror plane or pattern axis),
        // not features to repeat (#25338).
        if is_pattern(&d.kind)
            && s.selection.iter().any(|x| matches!(x, Sel::Feature { id } if s.doc.feature(*id).is_some_and(|f| !f.kind.is_construction())))
            && let Some(inp) = d.inputs.first_mut()
        {
            inp.accept = selection::FEATURES;
            inp.label = objects_label(inp.accept);
        }
        // Pre-selection: what is selected now becomes the input (first input that takes it); a
        // face or edge stands for its body where bodies are wanted. (Edit Text's selection is the
        // text it edits, not its path.)
        // A new Hole opened on selected sketch points (and no face) places at them: it starts in
        // Multiple placement with the points, as a click on a point with no face under it does (#3634).
        let hole_points = hole_preselected_points(s, &d, &s.selection);
        if !hole_points.is_empty() {
            set_hole_placement(&mut d, true);
        }
        let preselection: Vec<Sel> = if matches!(d.kind, Kind::Text(_)) {
            Vec::new()
        } else if hole_points.is_empty() {
            // A whole-body selection is a scope (`Session::selection_all_bodies`): resolve it into
            // the bodies, so Move and the other dialogs start with all of them (about 5 ms at
            // 56,000 bodies, once when the dialog opens).
            s.selected_items().unwrap_or_default()
        } else {
            hole_points
        };
        let sketch_as_profiles = matches!(d.kind, Kind::Extrude { .. } | Kind::Revolve { .. } | Kind::Emboss { .. })
            && d.inputs.first().is_some_and(|i| i.accept & PROFILES != 0);
        let mut sketch_preselected = false;
        let preselection: Vec<Sel> = if sketch_as_profiles {
            preselection
                .into_iter()
                .flat_map(|sel| match sel {
                    Sel::Feature { id } if s.doc.feature(id).is_some_and(|f| matches!(f.kind, FeatureKind::Sketch { .. })) => {
                        sketch_preselected = true;
                        let profiles = sketch_profiles(s, id);
                        if profiles.is_empty() && matches!(d.kind, Kind::Revolve { .. }) { vec![Sel::Feature { id }] } else { profiles }
                    }
                    sel => vec![sel],
                })
                .collect()
        } else {
            preselection
        };
        if matches!(d.kind, Kind::Thread { .. })
            && preselection.iter().filter(|sel| fits(FACES, sel)).take(2).count() > 1
            && let Some(input) = d.inputs.first_mut()
        {
            input.multi = true;
        }
        // Split Face's tool takes the 3D curves selected, all of them (#22414). Curves selected in
        // the sketch the command finished hold no sketch id yet: they are all taken, and named and
        // kept to one if planar once the dialog knows that sketch (`name_finished_sketch`).
        if matches!(d.kind, Kind::Surface(crate::dialogs_surface::Surf::SplitFace { .. }))
            && (crate::dialogs_surface::split_tool_takes_several(s, &preselection)
                || preselection.iter().filter(|x| matches!(x, Sel::SketchCurve { sketch: None, .. })).count() > 1)
            && let Some(input) = d.inputs.get_mut(crate::dialogs_surface::SPLIT_TOOL)
        {
            input.multi = true;
        }
        crate::pattern_components::start_with_components(&mut d, s, &preselection);
        // Select All's bodies are distinct already: each is taken without scanning those before it
        // (56,000 bodies would otherwise be over a billion comparisons as the dialog opens).
        let distinct_bodies = s.all_bodies_selected();
        for sel in &preselection {
            if !matches!(d.kind, Kind::OffsetPlane { .. } | Kind::Construct { .. }) && is_wire_point(s, sel) {
                continue;
            }
            // Construction features picked in History or Browser Features stand for their plane,
            // axis or point in every tool except ChatContext (#25338): e.g. Mirror takes a
            // pre-selected construction plane as the mirror plane, never as a feature to mirror.
            let as_construction = (!matches!(d.kind, Kind::ChatContext))
                .then(|| match sel {
                    Sel::Feature { id } => crate::timeline::viewport_sel_of_feature(&s.doc, *id),
                    _ => None,
                })
                .flatten();
            let sel = as_construction.as_ref().unwrap_or(sel);
            if matches!(d.kind, Kind::Revolve { .. })
                && let Sel::Feature { id } = sel
            {
                d.active = 0;
                if d.pick_sketch(s, *id) {
                    continue;
                }
            }

            // A sketch line drawn over a body edge is what a click there picks; a command that
            // takes edges and no sketch curves takes it as that edge (#8927).
            let as_edge = (!d.inputs.iter().any(|i| fits(i.accept, sel)) && d.inputs.iter().any(|i| i.accept & EDGES != 0))
                .then(|| sketch_curve_edge(s, sel))
                .flatten();
            let sel = as_edge.as_ref().unwrap_or(sel);
            // Align takes picked geometry as From, then To: what moves follows the From pick.
            if matches!(d.kind, Kind::Align { .. }) && matches!(sel, Sel::Face { .. } | Sel::Edge { .. } | Sel::Vertex { .. }) {
                if let Some(inp) = d.inputs.iter_mut().skip(1).find(|i| i.items.is_empty() && fits(i.accept, sel)) {
                    inp.items.push(sel.clone());
                }
                continue;
            }
            if matches!(d.kind, Kind::Align { components: true, .. }) || matches!(&d.kind, Kind::ScanAlign(f) if f.target_cloud.is_none()) {
                let occ = match sel {
                    Sel::Occurrence { path } if !path.is_empty() => Some(Sel::Occurrence { path: path.clone() }),
                    Sel::Body { name } => occurrence_path_of_body(s, name).map(|path| Sel::Occurrence { path }),
                    Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } => {
                        occurrence_path_of_body(s, body).map(|path| Sel::Occurrence { path })
                    }
                    _ => None,
                };
                if let Some(occ) = occ {
                    if let Some(inp) = d.inputs.first_mut()
                        && !inp.items.contains(&occ)
                    {
                        inp.items.push(occ);
                    }
                    continue;
                }
            }
            // Move/Copy keeps a selected component as the component: without Create Copy its
            // placement moves, with it the component is copied.
            if matches!(d.kind, Kind::Move { .. })
                && let Sel::Occurrence { path } = sel
                && !path.is_empty()
                && let Some(inp) = d.inputs.first_mut()
                && (inp.accept == BODIES || inp.accept == selection::BODY_OR_FEATURE)
            {
                if !inp.items.contains(sel) {
                    inp.items.push(sel.clone());
                }
                continue;
            }
            // Parting Draft: a selected planar face is the parting plane (and its body the body),
            // whether or not the design has other bodies.
            if let (Kind::PartingDraft { .. }, Sel::Face { body, index, .. }) = (&d.kind, sel)
                && planar_face(s, body, *index).is_some()
                && d.inputs.first().is_some_and(|plane| plane.items.is_empty() && fits(plane.accept, sel))
            {
                if let Some(plane) = d.inputs.get_mut(0) {
                    plane.items.push(sel.clone());
                }
                if let Some(target) = d.inputs.get_mut(1).filter(|target| target.items.is_empty()) {
                    target.items.push(Sel::Body { name: body.to_string() });
                }
                continue;
            }
            let as_body = match sel {
                Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } => Some(Sel::Body { name: body.to_string() }),
                _ => None,
            };
            if let Some(b) = as_body
                && let Some(inp) =
                    d.inputs.iter_mut().find(|i| takes_only_bodies(i) && i.label != targets::TARGETS && (i.multi || i.items.is_empty()))
            {
                if !inp.items.contains(&b) {
                    inp.items.push(b);
                }
                continue;
            }
            // A selected component is its bodies when the command takes bodies. One selected
            // placement still starts component Move before this dialog is built.
            if let Sel::Occurrence { path } = sel
                && let Some(inp) =
                    d.inputs.iter_mut().find(|i| takes_only_bodies(i) && i.label != targets::TARGETS && (i.multi || i.items.is_empty()))
            {
                if let Ok(names) = s.occurrence_bodies(path, true) {
                    let whole = names.clone();
                    let mut added = Vec::new();
                    for name in names {
                        let body = Sel::Body { name: name.clone() };
                        if !inp.multi {
                            if inp.items.is_empty() {
                                inp.items.push(body);
                            }
                            break;
                        }
                        if !inp.items.contains(&body) {
                            added.push(name);
                            inp.items.push(body);
                        }
                    }
                    crate::dialogs_assembly::picked_whole_component(&mut d, path, &whole, &added);
                }
                continue;
            }
            // A sketch selected for Offset Plane, or a curve of one, stands for the plane it lies on.
            let whole_sketch = match sel {
                Sel::SketchCurve { sketch: Some(id), .. } | Sel::ExternalSketchCurve { sketch: id, .. } => Sel::Feature { id: *id },
                _ => sel.clone(),
            };
            if matches!(d.kind, Kind::OffsetPlane { .. })
                && offset_base_sketch(s, &whole_sketch).is_some()
                && let Some(inp) = d.inputs.first_mut()
                && inp.items.is_empty()
            {
                inp.items.push(whole_sketch);
                continue;
            }
            // Sketch modify commands edit only the open sketch; never pre-fill their inputs with
            // curves, points or profiles preselected from another sketch (#33394).
            if matches!(d.kind, Kind::SketchModify(_)) && crate::sketch_modify_ui::from_other_sketch(s, sel) {
                continue;
            }
            // A curve of a finished sketch, as a click in the view selects it, is a curve pick in a
            // window that takes sketch curves, as Rib and Web do (#31406). Only an input of curves
            // takes it: a circle is no axis.
            let as_curve = (!d.inputs.iter().any(|i| fits(i.accept, sel)))
                .then(|| match sel {
                    Sel::ExternalSketchCurve { sketch, id } => Some(selection::curve_pick(id, *sketch, s.active_sketch)),
                    _ => None,
                })
                .flatten();
            let sel = as_curve.as_ref().unwrap_or(sel);
            // Planar-only inputs take planar faces only.
            let planar_ok = match sel {
                Sel::Face { body, index, .. } if matches!(d.kind, Kind::Sketch) => sketch_plane_face(s, body, *index).is_some(),
                Sel::Face { body, index, .. } => planar_face(s, body, *index).is_some(),
                _ => true,
            };
            let feature_body_ok = match sel {
                Sel::Feature { id } => s.doc.feature(*id).is_some_and(|f| f.kind.can_supply_bodies()),
                _ => true,
            };
            let takes = |i: &SelInput| {
                fits(i.accept, sel)
                    && (as_curve.is_none() || i.accept & CURVES != 0)
                    && (i.accept != AXIS_PICKS || id != "solid.coil")
                    && (i.multi || i.items.is_empty() || split_trim::adds_plane(&d.kind, i, sel))
                    && (planar_ok || i.accept & FACES != 0 || !matches!(sel, Sel::Face { .. }))
                    && (i.accept != AXIS_PICKS || takes_as_axis(s, sel))
                    && (feature_body_ok || i.accept & BODIES == 0 || i.accept & selection::FEATURES == 0)
                    && !i.rejects(sel)
            };
            if let Some(inp) = d.inputs.iter_mut().find(|i| takes(i)) {
                if matches!(d.kind, Kind::Split { trim: false, .. }) && inp.label == split_trim::SPLITTING_TOOL {
                    if !inp.items.is_empty() && !matches!(sel, Sel::Plane { .. }) {
                        continue;
                    }
                    inp.multi = !inp.items.is_empty();
                }
                retain_profile_list_sketch(&d.kind, inp, sel);
                if matches!(d.kind, Kind::Fillet { .. }) {
                    for x in crate::viewport::grouped_selection(s, sel) {
                        if !d.picked_edges.iter().any(|y| selection::same_item(y, &x)) {
                            d.picked_edges.push(x);
                        }
                    }
                }
                // Fillets and chamfers take an edge with its tangent chain, as a pick does.
                let picked = match (&d.kind, sel) {
                    (Kind::Fillet { chain, .. }, _) => fillet_edges(s, sel, *chain),
                    // One item per edge: a click selects all the pieces of an edge a seam splits,
                    // the clicked one first, and Measure takes that one.
                    (Kind::Measure { .. }, Sel::Edge { .. })
                        if crate::viewport::grouped_selection(s, sel).iter().any(|x| inp.items.iter().any(|y| selection::same_item(x, y))) =>
                    {
                        Vec::new()
                    }
                    (Kind::Measure { .. }, _) => vec![crate::viewport::measurement_selection(s, sel)],
                    _ if inp.multi => crate::viewport::grouped_selection(s, sel),
                    _ => vec![sel.clone()],
                };
                for x in picked {
                    if (distinct_bodies && matches!(x, Sel::Body { .. })) || !inp.items.iter().any(|y| selection::same_item(y, &x)) {
                        inp.items.push(x);
                    }
                }
            }
        }
        Self::take_component_bodies(app, &mut d);
        crate::sketch_modify_ui::take_drawn_points(app, &mut d, &preselection);
        // A primitive goes where a face or vertex is picked, standing on a planar face. The Box,
        // Sphere and Torus also go to a sketch point (#9403).
        if let Kind::Primitive { cmd, at, .. } = &mut d.kind {
            let sketch_points = !crate::primitive_placement::inputs(cmd).is_empty();
            *at = s.selection.iter().find_map(|sel| match sel {
                Sel::Face { body, index, point } => Some((*point, planar_face(s, body, *index).map(|(_, n)| n))),
                Sel::Vertex { point, .. } => Some((*point, None)),
                Sel::ExternalSketchPoint { .. } | Sel::SketchPoint { .. } | Sel::PlacedSketchPoint { .. } if sketch_points => {
                    crate::primitive_placement::world_point(s, sel).map(|p| (p, None))
                }
                _ => None,
            });
            if *cmd == "solid.coil" && d.inputs.first().and_then(|input| input.items.first()).is_some_and(|sel| matches!(sel, Sel::Plane { .. })) {
                *at = None;
            }
        }
        // Ordinary Extrude cannot use open curves. Keep the opening selection for Thin when
        // it identifies one sketch and there is no explicit profile or face pick.
        if let Kind::Extrude { thin, smart, .. } = &mut d.kind
            && let Some(input) = d.inputs.first_mut()
            && input.items.is_empty()
        {
            let curves: Vec<_> = preselection
                .into_iter()
                .filter_map(|sel| match sel {
                    Sel::SketchCurve { .. } => Some(sel),
                    Sel::ExternalSketchCurve { sketch, id } => Some(selection::curve_pick(&id, sketch, s.active_sketch)),
                    _ => None,
                })
                .collect();
            if !curves.is_empty()
                && let Some(sketch) = picks_sketch_in(s, &curves, None)
                && let Some(sketch) = crate::open_meshing::session_world(s).sketch(sketch)
                && curves.curve_ids().iter().all(|id| sketch.sketch.curve_index(id).is_some())
            {
                if *thin {
                    input.items = curves;
                } else {
                    smart.thin_preselection = curves;
                }
            }
        }
        // With nothing pre-selected, a single profile in the sketch being used is taken (#684:
        // not one a feature already builds from).
        if matches!(d.kind, Kind::Extrude { .. } | Kind::Revolve { .. })
            && !sketch_preselected
            && let Some(inp) = d.inputs.first_mut()
            && inp.items.is_empty()
        {
            inp.items = default_profiles(s);
        }
        if matches!(d.kind, Kind::SketchModify(crate::sketch_modify_ui::Mod::Mirror)) && app.preferences.sketch_mirror_auto_line {
            let state = s.model.state();
            if let Some(sketch) = s.active_sketch.and_then(|id| state.sketch(id)) {
                let mut lines = s.selection.iter().filter_map(|sel| {
                    let Sel::SketchCurve { id, sketch: from } = sel else { return None };
                    if from.is_some() && *from != s.active_sketch {
                        return None;
                    }
                    let curve = sketch.sketch.curves.get(sketch.sketch.curve_index(id)?)?;
                    (curve.construction && matches!(curve.kind, solidcraft_engine::sketch::CurveKind::Line { .. })).then_some(curve)
                });
                if let Some(line) = lines.next()
                    && lines.next().is_none()
                    && let Some(input) = d.inputs.get_mut(1)
                    && input.items.is_empty()
                {
                    input.items.push(Sel::SketchCurve { id: line.id.clone(), sketch: None });
                }
            }
        }
        d.sync_thread(s);
        d.sync_material(s);
        d.advance();
        // As-built opens on Components until they hold exactly two components (#21842, #23704).
        if crate::dialogs_assembly::as_built_wants_components(s, &d) {
            d.active = 0;
        }
        // Move/Copy opens on Selection, picked or not: more objects are picked first.
        if matches!(d.kind, Kind::Move { .. }) {
            d.active = 0;
        }
        // Preselected items are already the dialog's inputs: the control reply and the first
        // viewport paint must see the same measurement, without waiting for the panel to draw.
        update_measure(app, &mut d);
        Some(d)
    }

    fn sync_material(&mut self, s: &Session) {
        let Kind::Material { index, editor } = &mut self.kind else { return };
        let bodies = self.inputs.first().map(|input| input.items.body_names()).unwrap_or_default();
        editor.sync_selection(&s.doc, &bodies, index);
    }

    /// Resolve a newly selected face without replacing an authored size or changing the
    /// document. Clearing the face also clears a suggestion that no longer applies.
    fn sync_thread(&mut self, s: &Session) {
        let Kind::Thread { designation, suggested, of, options, side, .. } = &mut self.kind else { return };
        let picks = self.inputs.first().map(|i| i.items.as_slice()).unwrap_or_default();
        // The side of the face picked, for the Class row, an authored size or not: worked out
        // again only when the picks change.
        side.sync(s, picks);
        let automatic = suggested.as_deref() == Some(designation.as_str());
        if !designation.trim().is_empty() && !automatic {
            return;
        }
        if picks == of.as_slice() {
            return;
        }
        *of = picks.to_vec();
        *suggested = crate::dialogs_thread::suggested(s, picks, options);
        *designation = suggested.clone().unwrap_or_default();
    }

    pub fn rename(feature: u64, name: &str) -> Dialog {
        Dialog::new(Kind::Rename { feature, name: name.to_string() }, vec![])
    }

    pub fn rename_group(group: solidcraft_engine::doc::ids::ObjectId, name: &str) -> Dialog {
        Dialog::new(Kind::RenameGroup { group, name: name.to_string() }, vec![])
    }

    #[cfg(test)]
    pub fn confirm_delete(feature: u64, with: Vec<String>, fail: Vec<String>) -> Dialog {
        Dialog::confirm_delete_many(vec![feature], Vec::new(), with, fail)
    }

    pub fn confirm_delete_many(
        features: Vec<u64>,
        groups: Vec<solidcraft_engine::doc::ids::ObjectId>,
        with: Vec<String>,
        fail: Vec<String>,
    ) -> Dialog {
        Dialog::new(Kind::ConfirmDelete { features, groups, with, fail }, vec![])
    }

    pub fn edit_param(s: &Session, name: &str) -> Dialog {
        Dialog::new(Kind::EditParam { name: name.into(), expr: s.doc.param(name).map(|p| p.expr.clone()).unwrap_or_default() }, vec![])
    }

    /// An Extrude or Revolve works from `sketch`: it stays shown while the dialog is open, as an
    /// edited feature's sketch does (#6940).
    pub(crate) fn work_from_sketch(&mut self, sketch: u64) {
        if matches!(self.kind, Kind::Extrude { .. } | Kind::Revolve { .. }) {
            self.started_from_sketch = Some(sketch);
        }
    }

    /// The Name row's text (Extrude): what the feature is called, or will be.
    fn named(mut self, name: String) -> Self {
        self.extra.insert("name_default".into(), json!(name.clone()));
        self.extra.insert("name".into(), json!(name));
        self
    }

    /// Split Face's tool: a curve selected in the sketch the command finished as it started is
    /// held without that sketch's id. It is named by it, as a pick in the view names it, so the
    /// curves of one sketch stay together (#22414).
    pub(crate) fn name_finished_sketch(&mut self, s: &Session, sketch: u64) {
        if matches!(self.kind, Kind::Surface(crate::dialogs_surface::Surf::SplitFace { .. }))
            && let Some(tool) = self.inputs.get_mut(crate::dialogs_surface::SPLIT_TOOL)
        {
            crate::dialogs_surface::name_open_sketch(Some(sketch), &mut tool.items);
            // Planar curves are one pick, as before 3D curves.
            if !crate::dialogs_surface::split_tool_takes_several(s, &tool.items) {
                tool.items.truncate(1);
            }
            tool.multi = crate::dialogs_surface::split_tool_takes_several(s, &tool.items);
        }
    }

    /// Extrude and Revolve take the sketch they start from (#14128).
    pub(crate) fn take_sketch_profile(&mut self, s: &Session, sketch: u64) {
        if !matches!(self.kind, Kind::Extrude { .. } | Kind::Revolve { .. }) {
            return;
        }
        self.started_from_sketch = Some(sketch);
        // With no profile picked, what the field holds is the default taken with no sketch left
        // open, which can be a later sketch's: the one just edited comes first (#23342).
        let picked = s.selection.iter().any(|x| matches!(x, Sel::Profile { .. }));
        if let Some(inp) = self.inputs.first_mut()
            && (inp.items.is_empty() || (!picked && inp.items.iter().all(|x| matches!(x, Sel::Profile { .. }))))
        {
            inp.items = single_profile(s, sketch);
            self.advance();
        }
    }

    /// A new Revolve turns about its sketch's centreline when the sketch has exactly one. The
    /// sketch is the one the profiles picked are in, else `finished`, the sketch the command ended.
    /// With none or several centrelines the Axis stays empty. When only that line closes the
    /// sketch's profile, the whole sketch is the profile, as when it is picked by hand.
    ///
    /// Not in `for_command`, which also builds the dialog an edit fills in.
    pub(crate) fn take_centreline_axis(&mut self, s: &Session, finished: Option<u64>) {
        if !matches!(self.kind, Kind::Revolve { .. }) {
            return;
        }
        let [profile, axis, ..] = self.inputs.as_mut_slice() else { return };
        if !axis.items.is_empty() {
            return;
        }
        let sketch = match profile.items.first() {
            None => finished,
            Some(Sel::Profile { sketch, .. } | Sel::Feature { id: sketch }) => Some(*sketch),
            Some(_) => None,
        };
        let Some(sketch) = sketch else { return };
        let state = crate::open_meshing::session_world(s);
        let Some(solved) = state.sketch(sketch) else { return };
        let mut lines = solved.sketch.curves.iter().filter(|c| c.centerline && matches!(c.kind, solidcraft_engine::sketch::CurveKind::Line { .. }));
        let (Some(line), None) = (lines.next(), lines.next()) else { return };
        axis.items = vec![Sel::SketchCurve { id: line.id.clone(), sketch: Some(sketch) }];
        if profile.items.is_empty() && solved.profiles.is_empty() {
            let mut closed = solved.clone();
            let about = solidcraft_engine::doc::AxisRef::SketchLine { curve: line.id.clone(), sketch: Some(sketch) };
            solidcraft_engine::doc::revolve_axis_profiles(&mut closed, solidcraft_engine::doc::SketchId(sketch), &about);
            if !closed.profiles.is_empty() {
                profile.items = vec![Sel::Feature { id: sketch }];
            }
        }
        self.advance();
    }

    /// Make the first single input still empty (after the filled ones) active. Coil's Axis is
    /// optional and stays unvisited, so another profile click replaces the profile. A Hole's or
    /// Cylinder's Reference 2 is hidden while Reference 1 is a circle, so another face click
    /// moves the place again; a Hole's optional Target Bodies (#25466) is not visited then
    /// either, so the Face pick stays active. Align's Bodies is optional too (what the From pick
    /// is on moves): it is not visited, nor is a Tangent Plane's At point. A Joint side's snap between two faces is optional
    /// too, so a face pick goes on to the next face, not to the snap (#29708).
    fn advance(&mut self) {
        let count = self.visible_input_count();
        let circled = (0..count).any(|index| crate::hole_refs::hidden_input(self, index));
        let optional = |index: usize| {
            (index == 1 && matches!(self.kind, Kind::Primitive { cmd: "solid.coil", .. }))
                || (index == 0 && matches!(self.kind, Kind::Align { .. }))
                || (index == 2 && matches!(self.kind, Kind::TangentPlane { .. }))
                || matches!(self.inputs[index].label, "joint.side_1_snap" | "joint.side_2_snap")
                || crate::dialogs_move::optional_pivot(&self.kind, index)
                || crate::hole_refs::hidden_input(self, index)
                || (circled && matches!(self.kind, Kind::Hole { .. }) && self.inputs[index].label == targets::TARGETS)
        };
        if let Some(i) = self.inputs.iter().take(count).enumerate().position(|(index, i)| i.items.is_empty() && !optional(index)) {
            self.active = i;
        } else {
            self.active = self.active.min(count.saturating_sub(1));
        }
    }

    /// Is a required pick still missing? Then the next input asked for is a pick, so no value
    /// field (Combine's optional Offset, #25925; Joint's Angle, #35034) takes the keyboard yet.
    pub(crate) fn awaits_required_pick(&self) -> bool {
        match &self.kind {
            Kind::Combine { .. } => {
                // The first two inputs; Offset Faces and the placement references come after.
                let required = &self.inputs[..self.inputs.len().min(2)];
                required.iter().any(|i| i.items.is_empty()) && required.iter().any(|i| !i.items.is_empty())
            }
            Kind::Assembly(crate::dialogs_assembly::Asm::Joint(f)) => f.awaits_required_pick(&self.inputs),
            _ => false,
        }
    }

    /// Does this dialog make a feature that can be previewed live?
    pub fn previews(&self) -> bool {
        match &self.kind {
            Kind::Assembly(k) => return k.previews(),
            Kind::Sheet(k) => return k.previews(),
            Kind::Surface(_) => return true,
            Kind::SketchModify(k) => return k.previews(),
            Kind::Plastic(k) => return k.previews(),
            // Browser gear previews use the compute worker, including twisted teeth.
            Kind::Gear(_) => return true,
            Kind::Frame(_)
            | Kind::EndCap(_)
            | Kind::EndPlate(_)
            | Kind::Dogbone(_)
            | Kind::CellGrid(_)
            | Kind::LivingHinge(_)
            | Kind::RotateMember(_)
            | Kind::FramePlate(_)
            | Kind::FrameTrim(_)
            | Kind::Gusset(_)
            | Kind::TabSlot(_) => return true,
            Kind::Part(_) | Kind::PartSize(_) | Kind::InsertDrawing(_) | Kind::InsertAirfoil(_) => return true,
            Kind::PartingDraft { .. } => return !cfg!(target_arch = "wasm32"),
            Kind::Pulley(_) => return true,
            // Nothing shows until the plane is picked: the grid has no place before it.
            Kind::Tspline(_) => return self.inputs.first().is_some_and(|i| !i.items.is_empty()),
            Kind::TsplineEdit(_) => return false,
            // Web previews run synchronously; a modelled thread can take seconds.
            Kind::Thread { .. } => return !cfg!(target_arch = "wasm32") && self.extra.get("modeled").and_then(Value::as_bool).unwrap_or(false),
            // A spline of many teeth takes seconds too: its preview is for the desktop, where it is worked out
            // on a thread of its own.
            Kind::ShaftSpline(_) => return !cfg!(target_arch = "wasm32"),
            _ => {}
        }
        matches!(
            self.kind,
            Kind::Extrude { .. }
                | Kind::Revolve { .. }
                | Kind::Fillet { .. }
                | Kind::Shell { .. }
                | Kind::Dome { .. }
                | Kind::VertexChamfer { .. }
                | Kind::Draft { .. }
                | Kind::Mirror
                | Kind::Split { .. }
                | Kind::Rib { .. }
                | Kind::Emboss { .. }
                | Kind::ReplaceFace
                | Kind::DeleteFaces { .. }
                | Kind::Align { .. }
                | Kind::ScanAlign(_)
                | Kind::Remove
                | Kind::PathPattern { .. }
                | Kind::Pipe { .. }
                | Kind::SolidSweep { .. }
                | Kind::Stock { .. }
                | Kind::Scale { .. }
                | Kind::OffsetFaces { .. }
                | Kind::TransformFace { .. }
                | Kind::PatternRect { .. }
                | Kind::PatternCirc { .. }
                | Kind::Loft { .. }
                | Kind::Sweep { .. }
                | Kind::AnglePlane { .. }
                | Kind::TangentPlane { .. }
                | Kind::PathPlane { .. }
                | Kind::Midplane
                | Kind::Construct { .. }
                | Kind::Move { .. }
                // Its editor shows each part where the feature puts it (#28548).
                | Kind::CapturePosition(_)
                | Kind::Hole { .. }
                | Kind::Primitive { .. }
                | Kind::Combine { .. }
                | Kind::FingerJoint { .. }
                | Kind::BoundaryFill { .. }
        )
    }

    /// The main value (shown on the canvas too): label, kind and the expression.
    pub fn primary(&mut self) -> Option<(&'static str, ValueKind, &mut String)> {
        if matches!(self.kind, Kind::SketchModify(crate::sketch_modify_ui::Mod::Move { .. })) && crate::sketch_move_ui::enabled(&self.extra) {
            // The spatial canvas box reads its own world-axis fields.
            return None;
        }
        let move_field = crate::dialogs_move::value_field(self);
        let through_point = offset_through_point(self).is_some();
        let pattern_reference = self.pattern_reference_input(0).is_some();
        // Quantity and Extent works out the spacing, so the canvas value is the extent (#8523).
        let pattern_extent = pattern_distance(&self.extra, 0) == PatternDistance::CountExtent;
        // A spacing list is no single length to drag or type on the canvas.
        let pattern_list = matches!(pattern_distance(&self.extra, 0), PatternDistance::CountList | PatternDistance::CountTotal);
        Some(match &mut self.kind {
            Kind::Extrude { to_offset, .. } if to_object_on(&self.inputs) => ("To Offset", ValueKind::Length, to_offset),
            Kind::Extrude { distance, .. } => ("Distance", ValueKind::Length, distance),
            Kind::Revolve { angle, .. } => ("Angle", ValueKind::Angle, angle),
            // Variable and spline fillets have several independent radii. Their dialog
            // fields (and spline handles) remain available, but a single canvas radius
            // field or arrow would misrepresent the feature.
            Kind::Fillet { chamfer: false, .. }
                if matches!(self.extra.get("type").and_then(Value::as_str), Some("variable" | "spline" | "two_distance")) =>
            {
                return None;
            }
            Kind::Fillet { radius, chamfer, .. } => {
                let label = if *chamfer {
                    "Distance"
                } else if self.extra.get("type").and_then(Value::as_str) == Some("chord") {
                    "Chord length"
                } else {
                    "Radius"
                };
                (label, ValueKind::Length, radius)
            }
            Kind::Shell { thickness } => ("Thickness", ValueKind::Length, thickness),
            Kind::Dome { height, .. } => ("Height", ValueKind::Length, height),
            Kind::VertexChamfer { distance, .. } => ("Distance", ValueKind::Length, distance),
            Kind::Draft { angle } => ("Angle", ValueKind::Angle, angle),
            Kind::PartingDraft { angle, .. } => ("Angle", ValueKind::Angle, angle),
            Kind::Dogbone(c) => ("Diameter", ValueKind::Length, &mut c.diameter),
            Kind::Hole { diameter, opts, .. } => {
                // A thread or a bolt size sets the diameter: nothing to type on the canvas.
                if opts.tapped || opts.clearance {
                    return None;
                }
                ("Diameter", ValueKind::Length, diameter)
            }
            // A move's main value follows its type: a distance for the ones that translate
            // (along the axis dragged or tabbed to last, X at first; #4776), the angle for
            // Rotate. Point to Point is two picks with nothing to type.
            Kind::Move { mode, x, y, z, rx, ry, rz, angle } => match *mode {
                crate::dialogs_move::ROTATE => ("Angle", ValueKind::Angle, angle),
                crate::dialogs_move::POINT_TO_POINT => return None,
                _ => match move_field {
                    1 => ("Y", ValueKind::Length, y),
                    2 => ("Z", ValueKind::Length, z),
                    3 => ("X Angle", ValueKind::Angle, rx),
                    4 => ("Y Angle", ValueKind::Angle, ry),
                    5 => ("Z Angle", ValueKind::Angle, rz),
                    _ => ("X", ValueKind::Length, x),
                },
            },
            Kind::PatternRect { .. } if pattern_list => return None,
            Kind::PatternRect { .. } if pattern_reference => return None,
            Kind::PatternRect { extent, .. } if pattern_extent => ("ui.pattern_extent", ValueKind::Length, extent),
            Kind::PatternRect { spacing, .. } => ("ui.pattern_pitch", ValueKind::Length, spacing),
            Kind::PatternCirc { angle, .. } => ("Angle", ValueKind::Angle, angle),
            Kind::Section { offset, .. } => ("Distance", ValueKind::Length, offset),
            Kind::OffsetPlane { .. } if through_point => return None,
            Kind::OffsetPlane { offset } => ("Distance", ValueKind::Length, offset),
            Kind::PathPlane { t, .. } => ("Position (0 to 1)", ValueKind::Unitless, t),
            Kind::Rib { thickness, .. } => ("Thickness", ValueKind::Length, thickness),
            Kind::Emboss { depth, .. } => ("Depth", ValueKind::Length, depth),
            Kind::PathPattern { spacing, .. } => {
                (if self.extra.contains_key("distance") { "Distance" } else { "Spacing" }, ValueKind::Length, spacing)
            }
            Kind::Pipe { diameter, .. } => ("Diameter", ValueKind::Length, diameter),
            Kind::Stock { margin } => ("Margin", ValueKind::Length, margin),
            Kind::AnglePlane { angle, .. } => ("Angle", ValueKind::Angle, angle),
            Kind::Scale { per_axis: true, .. } => return None,
            Kind::Scale { factor, .. } => ("Scale", ValueKind::Unitless, factor),
            Kind::OffsetFaces { distance } => ("Distance", ValueKind::Length, distance),
            Kind::Sheet(k) => return k.primary(&self.inputs),
            Kind::Surface(k) => return k.primary(),
            Kind::Plastic(k) => return k.primary(),
            Kind::SketchModify(k) => return k.primary(move_field),
            _ => return None,
        })
    }

    /// From and To belong to sketch-relative Move. Keep their picks on toggling modes,
    /// but leave them out of the spatial form's selection flow.
    fn visible_input_count(&self) -> usize {
        if matches!(self.kind, Kind::SketchModify(crate::sketch_modify_ui::Mod::Move { .. })) && crate::sketch_move_ui::enabled(&self.extra) {
            self.inputs.len().min(2)
        } else {
            self.inputs.len()
        }
    }

    pub fn wants_picks(&self) -> bool {
        !self.inputs.is_empty()
    }

    /// While a pick dialog is open, its inputs alone show what the command will use.
    pub(crate) fn take_preselection(&mut self, s: &mut Session) {
        if self.wants_picks() && s.has_selection() {
            self.preselection = Some(std::sync::Arc::new(Preselection {
                design: s.design_token(),
                history: s.history_traversals(),
                sketch: s.active_sketch,
                all_bodies: s.all_bodies_selected(),
                items: std::mem::take(&mut s.selection),
            }));
            let _ = s.execute("select.clear", &json!({}));
        }
    }

    fn restore_preselection(&mut self, s: &mut Session) {
        let Some(saved) = self.preselection.take() else { return };
        // A newer selection wins. Even an identical face index can mean another face after an edit.
        // Undo also clears picks for steps that leave the authored design unchanged.
        if s.has_selection() || s.design_token() != saved.design || s.active_sketch != saved.sketch || s.history_traversals() != saved.history {
            return;
        }
        let saved = std::sync::Arc::unwrap_or_clone(saved);
        // The viewport keys highlights on the picks themselves. Restoring them leaves the view revision alone.
        s.selection = saved.items;
        s.selection_all_bodies = saved.all_bodies;
    }

    pub fn active_input(&self) -> Option<&SelInput> {
        self.inputs.get(self.active)
    }

    /// A pick in the active input takes the whole of what it stands for (a text's letters, a
    /// surface's faces) rather than the one item clicked. The chat's picks stay what was clicked
    /// (a rim is one edge there, not its pieces), as do Measure's and the print faces' (a click on
    /// one takes it out, not the other pieces of its surface in). The viewport lights the same.
    pub(crate) fn picks_whole(&self) -> bool {
        let one = matches!(self.kind, Kind::Measure { .. } | Kind::ChatContext | Kind::SaveMesh(_));
        !one && self.active_input().is_some_and(|i| i.multi)
    }

    /// Solid Extrude can use multiple coplanar body faces together as profiles.
    pub(crate) fn coplanar_face_profiles(&self, input: usize) -> Option<&SelInput> {
        if input == 0 && matches!(self.kind, Kind::Extrude { thin: false, .. }) { self.inputs.first() } else { None }
    }

    fn pattern_skip_command(&self) -> Option<&'static str> {
        match self.kind {
            Kind::PatternRect { .. } | Kind::PatternCirc { .. } | Kind::PathPattern { .. }
                if !self.pattern_uses_components() && !self.pattern_uses_faces() =>
            {
                dense::command(&self.kind)
            }
            _ => None,
        }
    }

    fn pattern_uses_components(&self) -> bool {
        is_pattern(&self.kind) && self.inputs.first().is_some_and(|i| i.accept == selection::OCCURRENCES)
    }

    pub(crate) fn pattern_reference_input(&self, direction: usize) -> Option<usize> {
        if self.pattern_uses_components() || self.pattern_uses_faces() {
            return None;
        }
        let label = *PATTERN_REFERENCE_LABELS.get(direction)?;
        self.inputs.iter().position(|input| input.label == label)
    }

    /// A pattern copying picked faces: what they close in (a pocket, hole or boss). It has no
    /// To Object, skipped copies or Join.
    pub(crate) fn pattern_uses_faces(&self) -> bool {
        is_pattern(&self.kind) && self.inputs.first().is_some_and(|i| i.accept == FACES)
    }

    pub(crate) fn pattern_skip_active(&self) -> bool {
        self.pattern_skip_command().is_some() && self.pattern_skip_selecting && !self.collapsed && !self.awaiting_pick
    }

    pub(crate) fn pattern_skipped(&self) -> (&[PatternAddress], &[PatternMember]) {
        (&self.skipped_pattern_slots, &self.skipped_pattern_members)
    }

    pub(crate) fn has_pattern_skips(&self) -> bool {
        !self.skipped_pattern_slots.is_empty() || !self.skipped_pattern_members.is_empty()
    }

    pub(crate) fn set_pattern_skipped(&mut self, mut slots: Vec<PatternAddress>, mut members: Vec<PatternMember>) {
        slots.retain(|address| matches!(address, PatternAddress::Steps(steps) if !steps.is_empty()));
        slots.sort_unstable();
        slots.dedup();
        members.sort_unstable();
        members.dedup();
        self.skipped_pattern_slots = slots;
        self.skipped_pattern_members = members;
    }

    /// A non-sketch, non-construction feature clicked in History or Browser Features while a
    /// pattern or Mirror is picking its objects (`active == 0`) switches Object Type to Features
    /// so the pick is taken rather than silently ignored (#28549).
    pub(crate) fn switch_pattern_to_features(&mut self, s: &Session, id: u64) -> bool {
        if self.active != 0
            || !is_pattern(&self.kind)
            || !self.inputs.first().is_some_and(|i| i.accept == BODIES || i.accept == selection::OCCURRENCES)
            || !s.doc.feature(id).is_some_and(|f| !matches!(f.kind, FeatureKind::Sketch { .. }) && !f.kind.is_construction())
        {
            return false;
        }
        self.set_pattern_object_type(s, 1);
        true
    }

    /// Switch a pattern or Mirror dialog's Object Type (`0` Bodies, `1` Features, `2` Components,
    /// `3` Faces),
    /// preserving each type's existing picks in `other_objects`.
    fn set_pattern_object_type(&mut self, s: &Session, ty: usize) {
        // A pattern of components is spaced by distance, not up to a reference: leaving the
        // reference pick behind would show a picker that changes nothing.
        if ty >= 2 && self.inputs.first().is_some_and(|i| i.accept != selection::OCCURRENCES && i.accept != FACES) {
            for direction in 0..PATTERN_REFERENCE_LABELS.len() {
                if self.pattern_reference_input(direction).is_some() {
                    set_pattern_reference(self, direction, false);
                }
            }
        }
        let Some(inp) = self.inputs.first_mut() else { return };
        let cur = match inp.accept {
            selection::FEATURES => 1,
            selection::OCCURRENCES => 2,
            FACES => 3,
            _ => 0,
        };
        if ty == cur {
            return;
        }
        let from_bodies = cur == 0;
        inp.accept = match ty {
            1 => selection::FEATURES,
            2 => selection::OCCURRENCES,
            3 => FACES,
            _ => BODIES,
        };
        inp.label = objects_label(inp.accept);
        // The pre-selection moved into this input when the dialog opened, so switching back
        // restores what that type held instead of losing it; each type keeps its own. Bodies
        // changed since Components was left become the placements they are in; Bodies left as
        // they came back (or giving no placement) give the Components kept back; and Components
        // with none kept take the placements of the Bodies kept.
        let saved = self.other_objects.get_mut(ty).map(std::mem::take).unwrap_or_default();
        let items = std::mem::take(&mut inp.items);
        let next = if ty == 2 {
            let unchanged = from_bodies && items == self.other_objects[0];
            if !saved.is_empty() && (!from_bodies || unchanged) {
                saved
            } else {
                let placed = crate::pattern_components::as_placements(s, if from_bodies { &items } else { &self.other_objects[0] });
                if placed.is_empty() { saved } else { placed }
            }
        } else {
            saved
        };
        if let Some(slot) = self.other_objects.get_mut(cur) {
            *slot = items;
        }
        // Bodies keeps a copy of what it came back with, so that leaving it unchanged for
        // Components can tell (the slot is written again when Bodies is left).
        if ty == 0 {
            self.other_objects[0].clone_from(&next);
        }
        inp.items = next;
        self.active = 0;
        self.error = None;
    }

    /// The chat's picker takes a step or a body clicked in the History or the Browser into the
    /// list that takes it, whichever list is active (#11318): make that list the active one.
    /// So does Parting Draft, whose plane and body fields take different things. Other dialogs
    /// keep their active input.
    pub(crate) fn activate_input_taking(&mut self, accept: Accept) {
        if !matches!(self.kind, Kind::ChatContext | Kind::PartingDraft { .. }) || self.active_input().is_some_and(|i| i.accept & accept != 0) {
            return;
        }
        if let Some(i) = self.inputs.iter().position(|i| i.accept & accept != 0) {
            self.active = i;
        }
    }

    /// Whether a round edge kept in `inp` stands for its centre: a construction point's input,
    /// or Move's pivot and points (`dialogs_move::sel_point`). Other point inputs take the
    /// centre as a vertex (`circle_centre_pick`).
    pub(crate) fn edge_is_centre(&self, inp: &SelInput) -> bool {
        inp.accept != selection::AXIS_PICKS
            && (matches!(self.kind, Kind::Move { .. }) || (matches!(self.kind, Kind::Construct { .. }) && inp.accept & selection::VERTICES != 0))
    }

    /// Does the active input pick component occurrences rather than bodies?
    pub(crate) fn takes_components(&self) -> bool {
        self.active == 0
            && (matches!(self.kind, Kind::Align { components: true, .. })
                || matches!(&self.kind, Kind::ScanAlign(f) if f.target_cloud.is_none())
                || self.pattern_uses_components())
    }

    /// Everything the inputs hold (for highlighting).
    pub fn items(&self) -> Vec<Sel> {
        self.inputs.iter().flat_map(|i| i.items.iter().cloned()).collect()
    }

    /// Faces Shell will open, including the tangent chain. Keep the input itself as the
    /// user's picks so switching the option off, clearing, and editing all remain reversible.
    fn shell_faces(&self, s: &Session) -> Option<std::sync::Arc<[Sel]>> {
        if !matches!(self.kind, Kind::Shell { .. }) || self.extra.get("tangent_chain").and_then(Value::as_bool) != Some(true) {
            return None;
        }
        let picks = sels(self, 0);
        // A body alone is a closed hollow: no faces to chain, so the chip and highlights use the
        // body pick itself (#794). Returning an empty face list would show "0 selected".
        if picks.iter().all(|p| !matches!(p, Sel::Face { .. })) {
            return None;
        }
        if let Ok(cache) = self.shell_chain.try_borrow()
            && let Some(chain) = cache.as_ref()
            && chain.revision == s.revision
            && chain.picks == picks
        {
            return Some(chain.faces.clone());
        }
        let state = crate::open_meshing::session_world(s);
        let mut by_body = std::collections::BTreeMap::<&str, Vec<Vec3>>::new();
        for pick in picks {
            if let Sel::Face { body, point, .. } = pick {
                by_body.entry(body).or_default().push(*point);
            }
        }
        let mut faces = Vec::new();
        for (name, points) in by_body {
            if let Some(body) = state.body(name) {
                faces.extend(solidcraft_engine::doc::tangent_face_chain(body, &points).into_iter().map(|(index, point)| Sel::Face {
                    body: name.to_string(),
                    index,
                    point,
                }));
            }
        }
        let faces: std::sync::Arc<[Sel]> = faces.into();
        if let Ok(mut cache) = self.shell_chain.try_borrow_mut() {
            *cache = Some(ShellChain { revision: s.revision, picks: picks.to_vec(), faces: faces.clone() });
        }
        Some(faces)
    }

    /// The other edges or sketch curves a Plane or Point Along Path runs along when its Tangent
    /// chain is on: the rest of the picked edge's or curve's chain, as the plane walks it
    /// ([`solidcraft_engine::doc::construct::along_path_chain`]), so the whole path lights up, not
    /// only the edge picked (#26900). They are never added to the input.
    fn path_chain_edges(&self, s: &Session) -> Option<std::sync::Arc<[Sel]>> {
        if !matches!(self.kind, Kind::PathPlane { chain: true, .. } | Kind::Construct { chain: Some(true), .. }) {
            return None;
        }
        let pick = self.inputs.first()?.items.first()?;
        if let Ok(cache) = self.path_chain.try_borrow()
            && let Some(kept) = cache.as_ref()
            && kept.revision == s.revision
            && kept.pick == *pick
        {
            return Some(kept.edges.clone());
        }
        let state = crate::open_meshing::session_world(s);
        let edges: std::sync::Arc<[Sel]> = match pick {
            Sel::Edge { body, index, .. } => {
                let b = state.body(body)?;
                let m = b.mesh();
                solidcraft_engine::doc::construct::along_path_chain(b, *index)
                    .into_iter()
                    .filter(|i| i != index)
                    .filter_map(|i| m.edges.get(i).map(|e| Sel::Edge { body: body.clone(), index: i, point: polyline_mid(e) }))
                    .collect()
            }
            // A sketch curve's chain is the curves of its sketch that continue it: the sketch the
            // pick names, the dialog's, or the one sketch holding the curve, as the command finds it.
            Sel::SketchCurve { id, sketch } => {
                let kept = match self.kind {
                    Kind::PathPlane { sketch, .. } => sketch,
                    _ => None,
                };
                let holding = || {
                    let mut found = state.sketches.iter().filter(|ss| ss.sketch.curve_index(id).is_some() || ss.sketch.wire_index(id).is_some());
                    found.next().filter(|_| found.next().is_none()).map(|ss| ss.feature)
                };
                let source = sketch.or(kept).or_else(holding)?;
                solidcraft_engine::doc::construct::along_path_sketch_chain(&state, source, id)
                    .into_iter()
                    .filter(|other| other != id)
                    .map(|other| Sel::SketchCurve { id: other, sketch: Some(source) })
                    .collect()
            }
            _ => return None,
        };
        if let Ok(mut cache) = self.path_chain.try_borrow_mut() {
            *cache = Some(PathChain { revision: s.revision, pick: pick.clone(), edges: edges.clone() });
        }
        Some(edges)
    }

    pub(crate) fn highlighted(&self, s: &Session) -> Vec<Sel> {
        if let Some(faces) = self.shell_faces(s) {
            return faces.to_vec();
        }
        // A tool feature's Target Bodies are lit only while that input is the one being picked:
        // lit the rest of the time, the whole target drew blue over the sketch being extruded
        // (owner, 0.67). The preview tints only the material the feature adds.
        let mut items: Vec<Sel> = self
            .inputs
            .iter()
            .enumerate()
            .filter(|(n, i)| i.label != targets::TARGETS || *n == self.active)
            .flat_map(|(_, i)| i.items.iter().cloned())
            .collect();
        if let Some(edges) = self.path_chain_edges(s) {
            items.extend(edges.iter().cloned());
        }
        items
    }

    pub fn highlight_key(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        serde_json::to_string(&self.items()).unwrap_or_default().hash(&mut h);
        self.active.hash(&mut h);
        h.finish()
    }

    /// The selection a hit would add to the active input.
    pub fn candidate(&self, s: &Session, h: &Hit) -> Option<Sel> {
        self.candidate_on(s, h, None)
    }

    /// The face under the cursor (the nearest face the pick ray meets, first among `hits`), looked
    /// up once for all the sketch points and round edges' centres among `hits` when the active
    /// input snaps face places to them (the Single hole's); `None` otherwise.
    pub(crate) fn face_snap(&self, s: &Session, hits: &[Hit]) -> Option<FaceSnap> {
        if !self.active_input().is_some_and(|i| snaps_to_points(i.accept)) {
            return None;
        }
        let Some(Hit::Face { body, index, .. }) = hits.iter().find(|h| matches!(h, Hit::Face { .. })) else { return None };
        let st = crate::open_meshing::session_world(s);
        let near: Vec<Vec3> = hits
            .iter()
            .filter_map(|h| match h {
                Hit::SketchPoint { sketch, at, .. } => st.sketch(*sketch).map(|ss| ss.plane.to_world(*at)),
                Hit::Edge { body, index, .. } => edge_circle_in(&st, body, *index).map(|(c, ..)| c),
                _ => None,
            })
            .collect();
        if near.is_empty() {
            return None;
        }
        Some(FaceSnap::new(s, body, *index, &near))
    }

    /// The sketch a sweep's profile is in, when the active input is the sweep's path: a
    /// sweep's path may never be a curve of the profile's own sketch, so such a curve is
    /// never a valid pick for the path (#2216). `None` when the dialog is not a sweep's
    /// path input, or when the profile is not picked yet.
    pub(crate) fn sweep_path_profile_sketch(&self, s: &Session) -> Option<u64> {
        let sweep = matches!(self.kind, Kind::Sweep { .. }) || matches!(self.kind, Kind::Surface(crate::dialogs_surface::Surf::Sweep(_)));
        if !sweep || self.active != 1 {
            return None;
        }
        crate::dialogs_sweep::profile_sketch(&self.inputs.first()?.items, s.active_sketch)
    }

    /// Inputs that take a whole run of sketch curves: paths, guide rails (including a loft's
    /// centerline) and Surface Loft sections. A sweep's profile and direction are separate picks.
    pub(crate) fn accepts_sketch_path(&self) -> bool {
        use crate::dialogs_surface::Surf;
        self.active_input().is_some_and(|input| input.accept & CURVES != 0)
            && match self.kind {
                Kind::Sweep { .. } | Kind::Surface(Surf::Sweep(_)) => self.active != 0,
                Kind::Pipe { .. } | Kind::Loft { .. } | Kind::Surface(Surf::Loft { .. }) => true,
                _ => false,
            }
    }

    /// The selection a hit would add to the active input, given the face under the cursor
    /// ([`Dialog::face_snap`] of the same hits). A face place picked on or near a sketch point that
    /// lies on that face (a circle's centre) is taken at the point, as a points input picks it.
    pub(crate) fn candidate_on(&self, s: &Session, h: &Hit, snap: Option<&FaceSnap>) -> Option<Sel> {
        // A centreline of the Frame Member being made is picked for Remove Tube, never into an
        // input (`dialogs_frame::click_tube`).
        if matches!(h, Hit::Centreline { .. }) {
            return None;
        }
        // A ghosted member's centreline end is a point for Frame Member's path alone (#15705).
        if matches!(h, Hit::MemberEnd { .. }) {
            let path = matches!(self.kind, Kind::Frame(_)) && self.active == 0;
            return path.then(|| crate::dialogs_frame::end_pick(s, h)).flatten().map(|(sel, _)| sel);
        }
        if matches!(self.kind, Kind::SketchModify(_)) {
            return crate::sketch_modify_ui::pick_candidate(self, s, h);
        }
        // Plane, Axis and Point take whatever a method of theirs builds from. An Edit Feature
        // form with a method chosen in its Type row takes picks in its own rows (#30164).
        if self.auto.is_some() && !self.rows_take_picks() {
            return auto::candidate(s, h);
        }
        // A sweep's path is never a curve of the profile's own sketch: the command refuses such
        // a path ("the path curves must be in one other sketch"), so the pick does not stop on
        // one and falls through to the next hit, the body's edge under the cursor (#2216).
        if let Some(sketch) = self.sweep_path_profile_sketch(s)
            && let Hit::SketchCurve { sketch: other, .. } = h
            && *other == sketch
        {
            return None;
        }
        if let Some(target) = self.extrude_target(s, h) {
            return Some(target);
        }
        if let Some(target) = self.reference_target(h) {
            return Some(target);
        }
        // A plane while the profiles are still empty: a new sketch on it.
        if let Hit::Plane { name, feature, .. } = h
            && crate::command_sketch::plane_starts_sketch(self)
        {
            return Some(Sel::Plane { name: name.clone(), feature: *feature });
        }
        // Finished sketches do not draw their origin. Do not let that invisible
        // hit steal a loft section pick from the face or profile behind it.
        // Explicit sketch points (including circle centres) remain apex picks.
        if self.active == 0
            && matches!(self.kind, Kind::Loft { .. })
            && let Hit::SketchPoint { sketch, id, .. } = h
            && id == "origin"
            && s.active_sketch != Some(*sketch)
        {
            return None;
        }
        let inp = self.active_input()?;
        if self.takes_components() {
            return match h {
                Hit::Face { body, .. } => occurrence_path_of_body(s, body).map(|path| Sel::Occurrence { path }),
                _ => None,
            };
        }
        if crate::dialogs_assembly::alignment_side(&self.kind, self.active).is_some()
            && let Hit::SketchCurve { sketch, id, straight: true, .. } = h
        {
            let sel = Sel::ExternalSketchCurve { sketch: *sketch, id: id.clone() };
            return crate::dialogs_assembly::alignment_accepts(s, self, &sel).then_some(sel);
        }
        // Only construction tools and Move/Copy's point inputs resolve wire-node references. In
        // particular, Hole must not silently freeze a wire node into a face position or accept an
        // unresolved ID.
        if matches!(h, Hit::SketchPoint3d { .. })
            && !matches!(self.kind, Kind::OffsetPlane { .. } | Kind::Construct { .. } | Kind::Frame(_))
            && inp.accept != crate::dialogs_move::PLACEMENT_POINTS
        {
            return None;
        }
        // Offset Plane's Plane: a curve of a sketch, not the one open, picks the sketch.
        if matches!(self.kind, Kind::OffsetPlane { .. })
            && self.active == 0
            && let Hit::SketchCurve { sketch, .. } = h
            && s.active_sketch != Some(*sketch)
        {
            let sel = Sel::Feature { id: *sketch };
            return offset_base_sketch(s, &sel).map(|_| sel);
        }
        // Features are also picked on the canvas: a face stands for the feature that made it.
        if inp.accept == selection::FEATURES {
            return match h {
                Hit::Face { body, index, point } => feature_of_face(s, body, *index, *point).map(|id| Sel::Feature { id }),
                _ => None,
            };
        }
        if snaps_to_points(inp.accept)
            && let Hit::SketchPoint { sketch, id, at } = h
        {
            // No face under the cursor: there is no face place to take, so a new Single hole takes
            // the point as Multiple does (`Dialog::pick` switches the placement) instead of
            // ignoring the click (#3634). With a face under it, the face is picked as before.
            let Some(snap) = snap else {
                return single_hole_takes_free_points(self).then(|| Sel::SketchPoint { id: format!("{sketch}:{id}") });
            };
            return snap.place_at(crate::open_meshing::session_world(s).sketch(*sketch)?.plane.to_world(*at));
        }
        if let Some(sel) = self.circle_centre_pick(s, inp, h, snap) {
            return Some(sel);
        }
        // A mesh body has no vertices or edges to pick, and its own surface is its triangles: a
        // point input of a construction or Align Scan takes the exact point the pointer's ray meets on one (#16400, #14353).
        if matches!(self.kind, Kind::Construct { .. } | Kind::ScanAlign(_))
            && inp.accept & selection::VERTICES != 0
            && let Hit::Face { body, point, .. } = h
            && is_mesh_body(s, body)
        {
            return Some(Sel::Vertex { body: body.clone(), point: *point });
        }
        // The snap looked the face under the cursor up already, planar or not.
        let sketch = matches!(self.kind, Kind::Sketch);
        let sel = inp.accepts(h, s.active_sketch, |body, face| {
            snap.and_then(|f| f.planar(body, face))
                .unwrap_or_else(|| if sketch { sketch_plane_face(s, body, face) } else { planar_face(s, body, face) }.is_some())
        })?;
        if inp.rejects(&sel) {
            return None;
        }
        let coil = matches!(self.kind, Kind::Primitive { cmd: "solid.coil", .. });
        (inp.accept != AXIS_PICKS || if coil { coil_takes_as_axis(s, &sel) } else { takes_as_axis(s, &sel) })
            .then_some(sel)
            .filter(|sel| crate::dialogs_assembly::alignment_accepts(s, self, sel))
    }

    /// A round edge where a 3D point is wanted stands for its centre: a construction point's
    /// input keeps the edge (its centre is found again as the model changes), a face place
    /// (a hole's) is taken at the centre when it lies on the face under the cursor, and any other
    /// point input takes the centre as a point. Inputs that take edges themselves keep the edge
    /// (Move's points find its centre, `dialogs_move::sel_point`).
    fn circle_centre_pick(&self, s: &Session, inp: &SelInput, h: &Hit, snap: Option<&FaceSnap>) -> Option<Sel> {
        let Hit::Edge { body, index, mid, .. } = h else { return None };
        let a = inp.accept;
        let places = snaps_to_points(a);
        if a & EDGES != 0 || (a & selection::VERTICES == 0 && !places) {
            return None;
        }
        let (centre, ..) = edge_circle(s, body, *index)?;
        if places {
            return snap?.place_at(centre);
        }
        Some(if matches!(self.kind, Kind::Construct { .. }) {
            Sel::Edge { body: body.clone(), index: *index, point: *mid }
        } else {
            Sel::Vertex { body: body.clone(), point: centre }
        })
    }

    /// A shown region behind a face is still a profile pick. With automatic To Object
    /// armed, keep collecting new regions on the selected plane before taking a target.
    pub(crate) fn profile_behind(&self, s: &Session, face: &Hit, profile: &Sel) -> bool {
        let Some(input) = self.active_input().filter(|i| i.accept & selection::PROFILES != 0) else { return false };
        if self.extrude_target(s, face).is_none() {
            return true;
        }
        if input.items.iter().any(|item| selection::same_item(item, profile)) {
            return false;
        }
        // Extrude's region indices belong to one sketch. Picking a different sketch would replace them.
        if let Sel::Profile { sketch, .. } = profile
            && let Some(existing) = input.items.iter().find_map(|p| match p {
                Sel::Profile { sketch, .. } => Some(sketch),
                _ => None,
            })
        {
            return existing == sketch;
        }
        input
            .items
            .first()
            .and_then(|p| profile_plane(s, p))
            .zip(profile_plane(s, profile))
            .is_some_and(|(a, b)| solidcraft_kernel::planar::same_plane(&a, &b))
    }

    /// With automatic To Object enabled and profiles picked, a face or vertex off their plane,
    /// or a plane parallel or at a slant to it, is the target rather than another profile. An
    /// explicitly active To Object or From Object input accepts such planes regardless of the
    /// automatic switching preference, and construction points too. A plane stays the plane and
    /// a construction point the point, so the extrude follows them when they move (#8527). A
    /// start plane may coincide with the profiles.
    fn extrude_target(&self, s: &Session, h: &Hit) -> Option<Sel> {
        let to_active = self.active_input().is_some_and(|i| i.label == TO_OBJECT || i.label == TO_OBJECT2);
        let from_active = self.active_input().is_some_and(|i| i.label == FROM_OBJECT);
        let Kind::Extrude { thin, smart, .. } = &self.kind else { return None };
        if !to_active && !from_active && (*thin || self.active != 0 || !smart.auto_to_object || smart.profiles_chosen) {
            return None;
        }
        let reference = profile_plane(s, self.inputs.first()?.items.first()?)?;
        let sel = match h {
            // A plane the extrusion runs along gives no end.
            Hit::Plane { name, feature, .. } => {
                let plane = plane_of_pick(s, name, *feature)?;
                if plane.normal().dot(reference.normal()).abs() < 1e-9 {
                    return None;
                }
                Sel::Plane { name: name.clone(), feature: *feature }
            }
            Hit::ConstructionPoint { name, feature } if to_active || from_active => Sel::ConstructionPoint { name: name.clone(), feature: *feature },
            _ if to_active || from_active => return None,
            Hit::Face { body, index, point } => Sel::Face { body: body.clone(), index: *index, point: *point },
            Hit::Vertex { body, point } => Sel::Vertex { body: body.clone(), point: *point },
            _ => return None,
        };
        (from_active || object_target(s, &reference, &sel)).then_some(sel)
    }

    /// A Hole's or a Revolve's To Object takes an origin or construction plane, or a construction
    /// point, as Extrude's does, and the feature follows it (#8527). The command refuses a plane the
    /// hole runs along; a revolve ends its solid in a plane that does not hold its axis.
    fn reference_target(&self, h: &Hit) -> Option<Sel> {
        if !matches!(self.kind, Kind::Hole { .. } | Kind::Revolve { .. }) || !self.active_input().is_some_and(|i| i.label == TO_OBJECT) {
            return None;
        }
        match h {
            Hit::Plane { name, feature, .. } => Some(Sel::Plane { name: name.clone(), feature: *feature }),
            Hit::ConstructionPoint { name, feature } => Some(Sel::ConstructionPoint { name: name.clone(), feature: *feature }),
            _ => None,
        }
    }

    /// Take a pick as the extrude's To Object (see [`Dialog::extrude_target`]): the extent turns to
    /// To Object with it. False when the pick is not one.
    fn take_extrude_target(&mut self, s: &Session, sel: &Sel) -> bool {
        if self.active != 0
            || !matches!(
                self.kind,
                Kind::Extrude { thin: false, smart: crate::smart_extrude::Smart { auto_to_object: true, profiles_chosen: false, .. }, .. }
            )
        {
            return false;
        }
        let Some(reference) = self.inputs.first().and_then(|i| i.items.first()).and_then(|first| profile_plane(s, first)) else { return false };
        if !object_target(s, &reference, sel) {
            return false;
        }
        set_to_object(&mut self.inputs, &mut self.active, true);
        let Some(at) = self.inputs.iter().position(|i| i.label == TO_OBJECT) else { return false };
        if let Some(input) = self.inputs.get_mut(at) {
            input.items = vec![sel.clone()];
        }
        self.active = at;
        if let Kind::Extrude { all, .. } = &mut self.kind {
            *all = false;
        }
        self.focus = true;
        self.error = None;
        self.sync_thread(s);
        self.sync_material(s);
        true
    }

    /// Give the keyboard to the form's value field `id`, its text selected, once the pointer is
    /// idle: where a pick gives it when values have no boxes in the view (#9479).
    pub(crate) fn give_keyboard(&mut self, id: egui::Id) {
        self.value_focus = Some(id);
        self.restore_value_focus = true;
    }

    /// A sketch clicked in the Browser or History fills a path or rail with its curves.
    /// Profiles takes every profile of what was drawn (`drawn_profiles`, #6106), as when the
    /// sketch is selected before the command starts. The island inside another profile's hole is
    /// left out, or it would fill the hole. Sweep and the surface Extrude, Revolve and Sweep take
    /// the sketch the same way (#7381); both lofts add its profiles as sections after the ones
    /// already there, in click order, as picks in the view do. False when the click is not one of
    /// those (the caller selects it as usual).
    pub fn pick_sketch(&mut self, s: &Session, id: u64) -> bool {
        if self.refuse_sketch(s, id) {
            return true;
        }
        // Offset Plane's Plane: the plane the sketch lies on.
        if self.active == 0 && matches!(self.kind, Kind::OffsetPlane { .. }) && offset_base_sketch(s, &Sel::Feature { id }).is_some() {
            if let Some(input) = self.inputs.first_mut() {
                input.items.clear();
            }
            self.pick(s, Sel::Feature { id });
            return true;
        }
        use crate::dialogs_surface::Surf;
        let sections = matches!(self.kind, Kind::Loft { .. } | Kind::Surface(Surf::Loft { .. }));
        let one_sketch = matches!(
            self.kind,
            Kind::Extrude { .. }
                | Kind::Revolve { .. }
                | Kind::Emboss { .. }
                | Kind::Sweep { .. }
                | Kind::Surface(Surf::Extrude { .. } | Surf::Revolve { .. } | Surf::Sweep(_))
        );
        let takes_profiles = self.active == 0 && (sections || one_sketch) && self.active_input().is_some_and(|i| i.accept & PROFILES != 0);
        if !takes_profiles && !self.accepts_sketch_path() {
            return false;
        }
        // A sweep's path is never in its profile's sketch (#2216): the sketch the path is already
        // drawn in is no profile for it, and the command would refuse the pair.
        let sweep = matches!(self.kind, Kind::Sweep { .. } | Kind::Surface(Surf::Sweep(_)));
        if sweep
            && takes_profiles
            && self.inputs.get(1).is_some_and(|path| path.items.iter().any(|x| matches!(x, Sel::SketchCurve { sketch: Some(k), .. } if *k == id)))
        {
            return false;
        }
        let profiles = if takes_profiles { sketch_profiles(s, id) } else { Vec::new() };
        if profiles.is_empty() {
            // Surface Loft keeps taking closed profiles first. An open sketch adds its chains
            // as further sections. A path or one rail replaces that row's previous picks.
            if self.accepts_sketch_path() && self.sweep_path_profile_sketch(s) != Some(id) {
                let curves = sketch_path_curves(s, id);
                if curves.is_empty() {
                    return false;
                }
                self.take_box(s, curves, sections && self.active == 0);
                self.focus = true;
                self.error = None;
                return true;
            }
            if matches!(self.kind, Kind::Revolve { .. })
                && let Some(input) = self.inputs.first_mut()
            {
                input.items = vec![Sel::Feature { id }];
                return true;
            }
            return false;
        }
        // Selecting a sketch from Browser or History also changes the context for Invert,
        // even if the user then clears every profile from this input (#18704).
        if matches!(self.kind, Kind::Extrude { .. }) {
            self.profile_invert_sketch = Some(id);
        }
        let Some(input) = self.inputs.first_mut() else { return false };
        if sections {
            // A plain click keeps a sketch already in, as a feature clicked into a list does, and
            // what it still lacks goes beside its last pick: the loft makes one section of
            // neighbouring picks of a sketch, and a later return to it another.
            let mut at = input.items.iter().rposition(|x| matches!(x, Sel::Profile { sketch, .. } if *sketch == id)).map(|i| i + 1);
            for profile in profiles {
                if input.items.contains(&profile) {
                    continue;
                }
                match at {
                    Some(i) => {
                        input.items.insert(i, profile);
                        at = Some(i + 1);
                    }
                    None => input.items.push(profile),
                }
            }
        } else {
            input.items = profiles;
        }
        self.drag_undo.picked();
        if !input.multi {
            self.advance();
        }
        // The field the user clicked into has its pick, as after a pick in the view.
        self.awaiting_pick = false;
        self.pick_refused = None;
        self.profile_selection_changed = tracks_profile_selection(&self.kind);
        self.profiles_picked_in.insert(id);
        self.focus = true;
        self.error = None;
        self.sync_thread(s);
        true
    }

    /// A sketch clicked (in the view, the Browser or the History) while a pattern or Mirror waits
    /// for its bodies or features: a sketch is neither, so the dialog says what to do instead of
    /// taking nothing in silence (#10057). False when the click is not one of those.
    pub fn refuse_sketch(&mut self, s: &Session, id: u64) -> bool {
        if self.active != 0
            || !is_pattern(&self.kind)
            || !self.inputs.first().is_some_and(|i| i.accept == BODIES || i.accept == selection::FEATURES)
            || !s.doc.feature(id).is_some_and(|f| matches!(f.kind, FeatureKind::Sketch { .. }))
        {
            return false;
        }
        self.error = Some(SKETCH_NOT_OBJECT.to_string());
        true
    }

    /// Esc on a dialog that has accumulated places (Move/Copy's point to point "To", a surface's
    /// "Keep" points): the first press empties those lists and keeps the dialog open, so the
    /// places just picked are cancellable without losing the dialog (#24375); the next press
    /// closes it like any other. Only multi inputs that take several places (`places()`) count:
    /// single picks and ordinary multi selections are left for the next Esc, as everywhere else.
    /// True when it emptied something, which is how the two callers above let the press stop here.
    pub(crate) fn cancel_pending_places(&mut self) -> bool {
        // the Weld panel's picked length or Instances to skip: back to the whole row (6d)
        if let Kind::Weld(state) = &mut self.kind
            && (state.panel.section_picked.is_some() || state.panel.skipping)
        {
            (state.panel.section_picked, state.panel.skipping) = (None, false);
            return true;
        }
        let mut cleared = false;
        for input in &mut self.inputs {
            if input.multi && input.places && !input.items.is_empty() {
                input.items.clear();
                cleared = true;
            }
        }
        if cleared {
            self.list_hover = None;
            self.pick_refused = Some("dialog.places_cleared");
        }
        cleared
    }

    /// A pick in the viewport (already accepted by the active input).
    pub fn pick(&mut self, s: &Session, mut sel: Sel) {
        self.drag_undo.picked();
        if transform_face::take_pivot(s, self, &sel) {
            return;
        }
        self.awaiting_pick = false;
        self.pick_refused = None;
        // A Single hole takes a face place; a sketch point picked as itself had no face under the
        // cursor (`candidate_on`), so the hole goes to Multiple placement and takes it there (#3634).
        if matches!(sel, Sel::SketchPoint { .. }) && single_hole_takes_free_points(self) {
            set_hole_placement(self, true);
        }
        if self.active_input().is_some_and(|i| i.rejects(&sel)) {
            return;
        }
        // Align Scan takes source points even when the viewport shows them in a new placement.
        if let Kind::ScanAlign(form) = &self.kind
            && let Sel::PointCloudPoint { cloud, index, point } = &mut sel
            && form.target_cloud == Some(*cloud)
        {
            let Some(source) = s.doc.point_clouds.iter().find(|c| c.id == *cloud).and_then(|c| c.world_point(*index)) else {
                self.pick_refused = Some("scan_align.err_pick_target");
                return;
            };
            *point = source;
        }
        // A body-or-feature input only takes features that can supply bodies, and while editing a
        // feature it cannot reference itself or a later timeline feature.
        if let Sel::Feature { id } = sel
            && self.active_input().is_some_and(|i| i.accept & BODIES != 0 && i.accept & selection::FEATURES != 0)
        {
            if let Some(f) = s.doc.feature(id)
                && !f.kind.can_supply_bodies()
            {
                self.error = Some(format!("`{}` produces no bodies", f.name));
                return;
            }
            if let Some((eid, _)) = self.editing
                && let (Some(pick_pos), Some(edit_pos)) =
                    (s.doc.features.iter().position(|f| f.id == id), s.doc.features.iter().position(|f| f.id == eid))
                && pick_pos >= edit_pos
            {
                let pick_name = s.doc.feature(id).map_or("This feature", |f| f.name.as_str());
                let edit_name = s.doc.feature(eid).map_or("this feature", |f| f.name.as_str());
                self.error = Some(format!("`{pick_name}` must come before `{edit_name}` in the timeline"));
                return;
            }
        }
        if matches!(self.kind, Kind::SketchModify(_)) && crate::sketch_modify_ui::from_other_sketch(s, &sel) {
            return;
        }
        // Move/Copy moves one kind at a time (`dialogs_move::admit`).
        let Some(sel) = crate::dialogs_move::admit(s, &mut *self, sel) else { return };
        // Endplate Connector's Member Ends take only ends that fit the type, and say why not.
        if let Kind::EndPlate(k) = &self.kind
            && self.active == 0
            && let Some(why) = crate::dialogs_end_plate::refused_end(s, k, &self.inputs, &sel)
        {
            self.error = Some(why);
            return;
        }
        // Frame Member's Corner Overrides take only corners of the frame, and say why not.
        if let Kind::Frame(m) = &self.kind
            && self.active == 2
            && let Some(why) = crate::dialogs_frame::refused_corner(s, m, &self.inputs, &sel)
        {
            self.error = Some(why);
            return;
        }
        // Split Body's tool takes a whole body only when it is a surface body, not the one it
        // splits, and says why not.
        if matches!(self.kind, Kind::Split { .. })
            && self.active == 1
            && let Sel::Body { name } = &sel
            && let Some(why) = split_tool_body_refusal(s, &self.inputs, name)
        {
            self.error = Some(why);
            return;
        }
        // Plane, Axis and Point: the pick is the tool's, which chooses the method again. In an
        // Edit Feature form with a method chosen it goes to the row, as before the Type row
        // (#30164); with Automatic chosen, the picks choose the method there too.
        if !self.rows_take_picks()
            && let Some(a) = &mut self.auto
        {
            a.toggle(sel);
            self.error = None;
            self.focus = true;
            return;
        }
        if !crate::dialogs_assembly::alignment_accepts(s, self, &sel) || self.take_extrude_target(s, &sel) {
            return;
        }
        // A deliberate profile pick changes the sketch Invert operates on, even when this
        // same pick toggles the last profile off. A cleared input cannot identify that sketch.
        if self.active == 0
            && matches!(self.kind, Kind::Extrude { .. })
            && let Sel::Profile { sketch, .. } = &sel
        {
            self.profile_invert_sketch = Some(*sketch);
        }
        // A new placement plane replaces the saved direction; the Direction field can override it afterward.
        if self.active == 0 && matches!(self.kind, Kind::Primitive { cmd: "solid.coil", .. }) && matches!(sel, Sel::Plane { .. }) {
            self.extra.remove("base");
            self.extra.remove("axis");
            if let Kind::Primitive { at, .. } = &mut self.kind {
                *at = None;
            }
        }
        split_trim::prepare_tool_pick(self, &sel);
        // A list keeps the saved reference of each row still picked (`saved_rows`); Trim's tool
        // list drops its kept fixed plane once another tool is picked.
        if let Some(key) = stored_input_reference_key(self, self.active)
            && pick_replaces_stored_reference(self, self.active)
        {
            self.extra.remove(key);
        }
        // A plane picked again is a new pick: an older face plane no longer keeps its origin.
        if self.active == 0 && matches!(self.kind, Kind::OffsetPlane { .. }) {
            self.extra.remove("keep_origin");
        }
        if self.active == 1 {
            coil_diameter_from_pick(s, &mut self.kind, &sel);
        }
        crate::dialogs_cell_grid::input_touched(&self.kind, &mut self.extra, self.active);
        if let Kind::PathPlane { sketch, .. } = &mut self.kind {
            *sketch = None;
            self.extra.remove("path");
        }
        if self.active == 0 && tracks_profile_selection(&self.kind) {
            self.profile_selection_changed = true;
        }
        if self.active == 0
            && let Sel::Profile { sketch, .. } = &sel
        {
            self.profiles_picked_in.insert(*sketch);
        }
        let measure = matches!(self.kind, Kind::Measure { .. });
        // The chat's picks stay what was clicked: a rim is one edge there, not its pieces. So do
        // print faces: a click on one takes it out, not the other pieces of its surface in.
        let sel = if measure { crate::viewport::measurement_selection(s, &sel) } else { sel };
        let chain = matches!(self.kind, Kind::Fillet { chain: true, .. });
        let is_fillet = matches!(self.kind, Kind::Fillet { .. }) && self.active == 0;
        let single = if self.picks_whole() { crate::viewport::picked_selection(s, &sel) } else { vec![sel.clone()] };
        // Tangent chain: an edge brings the edges that continue it smoothly.
        let picked = if is_fillet
            && self.sheet_corners
            && let Some(corners) = sheet_face_corners(s, &sel)
        {
            corners
        } else if chain {
            fillet_edges(s, &sel, true)
        } else {
            single.clone()
        };
        // Extrude and revolve take profiles of one sketch; both lofts take sections
        // from several sketches and must keep their pick order.
        if let Some(inp) = self.inputs.get_mut(self.active) {
            retain_profile_sketch(&self.kind, inp, &sel);
        }
        // A body picked into Target Bodies is a choice by hand.
        targets::stop_choosing(self);
        clear_hole_saved_targets(self, self.active);
        let count = self.visible_input_count();
        let Some(inp) = self.inputs.get_mut(self.active) else { return };
        if is_fillet {
            self.chain_applied = chain;
            if picked.iter().all(|p| inp.items.iter().any(|x| selection::same_item(x, p))) {
                remove_fillet_picks(s, &mut self.picked_edges, &picked, self.sheet_corners);
            } else {
                for p in single {
                    if !self.picked_edges.iter().any(|x| selection::same_item(x, &p)) {
                        self.picked_edges.push(p);
                    }
                }
            }
        }
        // Split Face's tool: a plane, a face or a planar sketch's curve is the one pick, as
        // before 3D curves (clicking it again keeps it, and the dialog moves on); 3D curves add up,
        // and the input takes several picks while they are its picks.
        if matches!(self.kind, Kind::Surface(crate::dialogs_surface::Surf::SplitFace { .. })) && self.active == crate::dialogs_surface::SPLIT_TOOL {
            // Curves of the open sketch named by its id, as the view names them.
            let mut picked = picked;
            crate::dialogs_surface::name_open_sketch(s.active_sketch, &mut picked);
            crate::dialogs_surface::name_open_sketch(s.active_sketch, &mut inp.items);
            if crate::dialogs_surface::split_tool_pick_is_whole(s, &picked) {
                inp.items = picked.into_iter().take(1).collect();
            } else {
                inp.multi = true;
                inp.toggle(picked);
                crate::dialogs_surface::tidy_split_tool(&mut inp.items);
            }
            inp.multi = crate::dialogs_surface::split_tool_takes_several(s, &inp.items);
        } else {
            inp.toggle(picked);
        }
        self.focus = true;
        // A measurement is between two items: a third pick starts over from the last one. With
        // the panel's spacing option on, picks add up instead, as far as one measurement takes.
        let most = if matches!(self.kind, Kind::Measure { spacing: true, .. }) { MEASURE_SPACING_ITEMS } else { 2 };
        if matches!(self.kind, Kind::Measure { .. }) && inp.items.len() > most {
            let keep = inp.items.split_off(inp.items.len() - 1);
            inp.items = keep;
        }
        let picked_at = self.active;
        if !inp.multi && !inp.items.is_empty() && self.active + 1 < count {
            self.advance();
        }
        // Move by points or about an axis: once a body is in, go on to the empty From, Point or
        // Axis (#6170), so the next click picks it instead of another body. Free Move's Pivot is
        // optional and stays unvisited.
        if let Kind::Move { mode: crate::dialogs_move::ROTATE | crate::dialogs_move::POINT_TO_POINT | crate::dialogs_move::POINT_TO_POSITION, .. } =
            self.kind
            && self.active == 0
            && self.inputs.first().is_some_and(|i| !i.items.is_empty())
            && self.inputs.get(1).is_some_and(|i| i.items.is_empty())
        {
            self.active = 1;
        }
        self.error = None;
        self.sync_thread(s);
        self.sync_material(s);
        if let Kind::Primitive { cmd, at, .. } = &mut self.kind {
            let picked = self.inputs.get(picked_at).and_then(|i| i.items.first());
            crate::primitive_placement::picked(s, cmd, at, &mut self.extra, picked);
        }
        crate::dialogs_assembly::resolve_alignment_order(s, self, None);
    }

    /// Thread's faces turn grouped, so faces add up: a box with the add key (Ctrl/Shift), or an
    /// add pick of another face ([`Dialog::add_thread_face`]). The face already in is regrouped
    /// as a grouped pick takes it, with the other pieces of its surface.
    fn group_thread_faces(&mut self, s: &Session) {
        if self.active != 0 || !matches!(self.kind, Kind::Thread { .. }) {
            return;
        }
        let Some(inp) = self.inputs.first_mut() else { return };
        if inp.multi {
            return;
        }
        inp.multi = true;
        let mut items: Vec<Sel> = Vec::new();
        for item in std::mem::take(&mut inp.items) {
            for piece in crate::viewport::picked_selection(s, &item) {
                if !items.iter().any(|x| selection::same_item(x, &piece)) {
                    items.push(piece);
                }
            }
        }
        inp.items = items;
    }

    /// The add key can open a list on inputs where a plain click replaces a single pick.
    pub(crate) fn prepare_add_pick(&mut self, s: &Session, sel: &Sel) {
        if let Some(input) = self.inputs.get_mut(self.active)
            && split_trim::adds_plane(&self.kind, input, sel)
        {
            input.multi = true;
        }
        self.add_thread_face(s, sel);
    }

    /// A pick made with the add key (Ctrl/Shift) into Thread's faces, before it is taken: a face
    /// other than the one in adds to it, so one Thread threads both (#29692). A plain pick
    /// replaces the face; so does an add pick of the first face or of the face already in, which
    /// keeps a single-face thread, and a pick the input refuses changes nothing.
    pub(crate) fn add_thread_face(&mut self, s: &Session, sel: &Sel) {
        let Some(inp) = self.inputs.first() else { return };
        if self.active != 0 || !matches!(self.kind, Kind::Thread { .. }) || inp.multi || inp.items.is_empty() || !matches!(sel, Sel::Face { .. }) {
            return;
        }
        let picked = crate::viewport::picked_selection(s, sel);
        if inp.items.iter().all(|x| picked.iter().any(|p| selection::same_item(x, p))) {
            return;
        }
        self.group_thread_faces(s);
    }

    /// Box selection result: replace (or add to) the active input.
    pub fn take_box(&mut self, s: &Session, sels: Vec<Sel>, add: bool) {
        self.drag_undo.picked();
        if self.active == 1 && transform_face::pivot_input(self).is_some() {
            // A marquee is not a click on one offered point.
            return;
        }
        // A marquee over a frame takes only its corners into Corner Overrides.
        let mut sels = match &self.kind {
            Kind::Frame(m) if self.active == 2 => {
                sels.into_iter().filter(|x| crate::dialogs_frame::refused_corner(s, m, &self.inputs, x).is_none()).collect()
            }
            // A marquee over members in Trim/Extend's To takes the members, not each edge's line.
            Kind::FrameTrim(_) if self.active == 1 => crate::dialogs_frame::trim_window(s, sels),
            Kind::SketchModify(_) => sels.into_iter().filter(|x| !crate::sketch_modify_ui::from_other_sketch(s, x)).collect(),
            _ => sels,
        };
        // A marquee that takes nothing leaves the picks as they are (#27315): a click whose
        // pointer moved a few pixels is read as a tiny box, and it must not clear what was picked.
        if sels.is_empty() {
            return;
        }
        if self.active == 1 && matches!(self.kind, Kind::Split { trim: false, .. }) {
            sels.retain(|sel| {
                self.active_input().is_some_and(|input| fits(input.accept, sel) && !input.rejects(sel))
                    && !matches!(sel, Sel::Body { name } if split_tool_body_refusal(s, &self.inputs, name).is_some())
            });
            let Some(tool) = sels.first() else { return };
            split_trim::prepare_tool_pick(self, tool);
            if matches!(tool, Sel::Plane { .. }) {
                sels.retain(|pick| matches!(pick, Sel::Plane { .. }));
                if let Some(input) = self.inputs.get_mut(1) {
                    input.multi = sels.len() > 1 || (add && matches!(input.items.first(), Some(Sel::Plane { .. })));
                    if input.multi {
                        input.items.retain(|pick| matches!(pick, Sel::Plane { .. }));
                    }
                }
            }
        }
        if let Some(key) = stored_input_reference_key(self, self.active)
            && pick_replaces_stored_reference(self, self.active)
        {
            self.extra.remove(key);
        }
        crate::dialogs_cell_grid::input_touched(&self.kind, &mut self.extra, self.active);
        if let Kind::PathPlane { sketch, .. } = &mut self.kind {
            *sketch = None;
            self.extra.remove("path");
        }
        if self.active == 0 && tracks_profile_selection(&self.kind) {
            self.profile_selection_changed = true;
        }
        if self.active == 0 {
            // The profiles boxed, and those a box that replaces the picks takes away.
            let replaced = if add { Vec::new() } else { self.inputs.first().map(|i| i.items.clone()).unwrap_or_default() };
            for x in sels.iter().chain(&replaced) {
                if let Sel::Profile { sketch, .. } = x {
                    self.profiles_picked_in.insert(*sketch);
                }
            }
        }
        let measure = matches!(self.kind, Kind::Measure { .. });
        let takes_components = self.takes_components();
        let is_fillet = matches!(self.kind, Kind::Fillet { .. }) && self.active == 0;
        let chain = matches!(self.kind, Kind::Fillet { chain: true, .. });
        if is_fillet && !add {
            self.picked_edges.clear();
            self.missing_edges.clear();
        }
        // As a click there: bodies boxed into Target Bodies stop the window choosing its operation.
        targets::stop_choosing(self);
        if add {
            self.group_thread_faces(s);
        }
        let Some(inp) = self.inputs.get_mut(self.active) else { return };
        if !add {
            inp.items.clear();
            // A replacing marquee starts the chains afresh: each item it takes is a new pick,
            // even one the chains held before.
            inp.chain_seeds.clear();
            inp.chain_written.clear();
        }
        let mut accepted = false;
        for x in sels {
            if inp.rejects(&x) {
                continue;
            }
            if takes_components {
                let occ = match x {
                    Sel::Occurrence { path } if !path.is_empty() => Some(Sel::Occurrence { path }),
                    Sel::Body { name } => occurrence_path_of_body(s, &name).map(|path| Sel::Occurrence { path }),
                    _ => None,
                };
                if let Some(occ) = occ {
                    accepted = true;
                    if !inp.items.contains(&occ) {
                        inp.items.push(occ);
                    }
                }
                continue;
            }
            let x = if measure { crate::viewport::measurement_selection(s, &x) } else { x };
            if !fits(inp.accept, &x) {
                continue;
            }
            retain_profile_list_sketch(&self.kind, inp, &x);
            accepted = true;
            if !inp.multi {
                inp.items.clear();
                inp.items.push(x);
                break;
            }
            if is_fillet {
                if !self.picked_edges.iter().any(|y| selection::same_item(y, &x)) {
                    self.picked_edges.push(x.clone());
                }
                for y in fillet_picks(s, &x, chain, self.sheet_corners) {
                    if !inp.items.iter().any(|z| selection::same_item(z, &y)) {
                        inp.items.push(y);
                    }
                }
            } else if !inp.items.iter().any(|y| selection::same_item(y, &x)) {
                inp.items.push(x);
            } else if inp.chain == Some(true)
                && inp.chain_written.iter().any(|y| selection::same_item(y, &x))
                && !inp.chain_seeds.iter().any(|(y, _)| selection::same_item(y, &x))
            {
                // Already listed through an earlier pick's chain, it is a pick of its own all the
                // same: unticking Tangent Chain keeps it.
                inp.chain_seeds.push((x, None));
            }
        }
        if accepted || !add {
            clear_hole_saved_targets(self, self.active);
        }
        // A marquee that took something is the pick a waiting pick field waited for (#10428).
        if accepted {
            self.awaiting_pick = false;
            self.pick_refused = None;
            if self.active == 0 && transform_face::pivot_input(self).is_some() {
                self.advance();
            }
        }
        if accepted
            && self.active == 0
            && matches!(self.kind, Kind::Primitive { cmd: "solid.coil", .. })
            && self.inputs.first().and_then(|input| input.items.first()).is_some_and(|sel| matches!(sel, Sel::Plane { .. }))
        {
            self.extra.remove("base");
            self.extra.remove("axis");
            if let Kind::Primitive { at, .. } = &mut self.kind {
                *at = None;
            }
        }
        self.sync_thread(s);
        self.sync_material(s);
    }

    /// Rebuild a Fillet or Chamfer dialog's edge input from the edges that were picked when
    /// Tangent Chain is ticked or unticked.
    pub fn sync_fillet_chain(&mut self, s: &Session) {
        let Kind::Fillet { chain, .. } = &self.kind else { return };
        if *chain == self.chain_applied {
            return;
        }
        self.chain_applied = *chain;
        // Ticked or unticked here, the box decides over an edited feature's saved choice.
        self.extra.remove("tangent_chain");
        self.rebuild_fillet_picks(s);
    }

    fn set_sheet_corners(&mut self, s: &Session, enabled: bool) {
        if self.sheet_corners != enabled {
            self.sheet_corners = enabled;
            self.rebuild_fillet_picks(s);
        }
    }

    fn rebuild_fillet_picks(&mut self, s: &Session) {
        let Kind::Fillet { chain, .. } = &self.kind else { return };
        let Some(inp) = self.inputs.first_mut() else { return };
        let mut items = Vec::new();
        for pick in &self.picked_edges {
            for x in fillet_picks(s, pick, *chain, self.sheet_corners) {
                if !items.iter().any(|y| selection::same_item(y, &x)) {
                    items.push(x);
                }
            }
        }
        inp.items = items;
        self.error = None;
    }

    /// Keep each input with Tangent Chain on ([`SelInput::chain`]) holding its picks' curve
    /// chains, whichever way its items changed (a click, a marquee, the selection the dialog
    /// opened with, a listed row's remove button): a new item is a pick and brings its chain,
    /// and stays a pick (to go back to when the switch is unticked) even when an earlier pick's
    /// chain already holds it; an item gone takes out the picks whose chain held it, with their
    /// chains, as picking a chain's edge again does.
    ///
    /// A chain is closed under walking on (the edge an edge runs on into depends on that edge
    /// alone), so the chain of a pick inside an earlier pick's chain lies inside that chain: it
    /// adds nothing, and holds nothing gone while the earlier pick stays. Such a pick is walked
    /// only once the earlier pick goes, so a marquee over a smooth loop of N edges walks once.
    pub fn sync_input_chains(&mut self, s: &Session) {
        // a weld's chain is the sketch's it floats on: the edges of parts its builder follows
        let weld = matches!(self.kind, Kind::Weld(_));
        let boundary = matches!(self.kind, Kind::Surface(crate::dialogs_surface::Surf::Boundary { .. }));
        for (index, inp) in self.inputs.iter_mut().enumerate() {
            if inp.chain != Some(true) || inp.items == inp.chain_written {
                continue;
            }
            let listed = selection::ItemSet::of(&inp.items);
            let written = selection::ItemSet::of(&inp.chain_written);
            let gone = selection::ItemSet::of(inp.chain_written.iter().filter(|x| !listed.contains(x)));
            // The picks so far, each checked against what is gone, then each new item as a pick.
            let mut seeds: Vec<(Sel, Option<Vec<Sel>>, bool)> = inp.chain_seeds.drain(..).map(|(x, chain)| (x, chain, true)).collect();
            let mut seeded = selection::ItemSet::of(seeds.iter().map(|(x, ..)| x));
            for x in &inp.items {
                if !written.contains(x) && seeded.insert(x) {
                    seeds.push((x.clone(), None, false));
                }
            }
            let mut items: Vec<Sel> = Vec::new();
            let mut have = selection::ItemSet::default();
            for (x, chain, old) in seeds {
                let chain = match chain {
                    Some(chain) => chain,
                    // Inside a chain kept before it (the picks so far come first, each checked
                    // against what is gone): its own chain adds nothing and holds nothing gone.
                    None if have.contains(&x) => {
                        inp.chain_seeds.push((x, None));
                        continue;
                    }
                    None if weld => crate::dialogs_weld::tangent_curves(s, &x),
                    None => input_curve_chain(s, &x, boundary && index == 0),
                };
                if old && chain.iter().any(|y| gone.contains(y)) {
                    continue;
                }
                for y in &chain {
                    if have.insert(y) {
                        items.push(y.clone());
                    }
                }
                inp.chain_seeds.push((x, Some(chain)));
            }
            inp.items = items.clone();
            inp.chain_written = items;
        }
    }

    /// Tick or untick input `i`'s Tangent Chain: ticked, each item picked so far brings its
    /// chain; unticked, the input goes back to the items picked by hand.
    pub fn set_input_chain(&mut self, s: &Session, i: usize, on: bool) {
        let Some(inp) = self.inputs.get_mut(i) else { return };
        if inp.chain.is_none() || inp.chain == Some(on) {
            return;
        }
        inp.chain = Some(on);
        if on {
            inp.chain_seeds.clear();
            inp.chain_written.clear();
        } else {
            inp.items = inp.chain_seeds.drain(..).map(|(x, _)| x).collect();
            inp.chain_written.clear();
        }
        self.error = None;
        self.sync_input_chains(s);
    }

    /// What input `i`'s list of picked items shows, one row each (#3683): what its chip counts.
    /// A rim or a surface split into pieces is one row, as it is one pick; a Shell with Tangent
    /// Chain lists every face it opens. Frame Member's path lists a point once for each time it
    /// is in it: each occurrence is in its own pair (#15705), and a pair is one row, its first
    /// point's (`dialogs_frame::path_entries`).
    #[cfg(test)]
    pub(crate) fn listed_items(&self, s: &Session, i: usize) -> Vec<Sel> {
        let Some(input) = self.inputs.get(i) else { return Vec::new() };
        if i == 0
            && let Some(faces) = self.shell_faces(s)
        {
            return faces.to_vec();
        }
        let rows = pick_list::Listing::get(self, s, i, input);
        (0..rows.len()).filter_map(|row| rows.item(row, &input.items).cloned()).collect()
    }

    /// Remove the missing saved edge at row `row` of the Edges list (#26245). OK's refusal to apply
    /// with missing edges goes when the last of them does.
    pub(crate) fn remove_missing_edge(&mut self, row: usize) {
        if row < self.missing_edges.len() {
            self.missing_edges.remove(row);
        }
        if self.missing_edges.is_empty() && self.error.as_deref() == Some(MISSING_EDGES) {
            self.error = None;
            self.refused = None;
        }
    }

    /// Remove a listed row's item from input `i`, as picking it again toggles it off: the
    /// pieces of its rim or surface go with it, and the hand-picked edges and the explicit
    /// profile choice follow. A face a Shell's tangent chain opens goes with the picks whose
    /// chain holds it. In Frame Member's path only row `row`'s entries go: a line, or a pair's two points.
    pub(crate) fn remove_listed(&mut self, s: &Session, i: usize, row: usize, item: &Sel) {
        let shell_chain = i == 0 && self.shell_faces(s).is_some();
        // A Fillet or Chamfer row its Tangent Chain brought goes with the picks whose chain holds
        // it, as picking it again would; else ticking Tangent Chain again brings it back.
        let fillet_chain = i == 0 && matches!(self.kind, Kind::Fillet { chain: true, .. }) && self.chain_applied;
        let state = s.world_state().ok();
        let mut gone = if shell_chain { Vec::new() } else { crate::viewport::grouped_selection(s, item) };
        gone.push(item.clone());
        if fillet_chain {
            let seeds: Vec<Sel> = self
                .picked_edges
                .iter()
                .filter(|seed| fillet_edges(s, seed, true).iter().any(|x| gone.iter().any(|g| selection::same_item(x, g))))
                .cloned()
                .collect();
            for seed in &seeds {
                gone.extend(fillet_edges(s, seed, true));
            }
            gone.extend(seeds);
        }
        crate::dialogs_cell_grid::input_touched(&self.kind, &mut self.extra, i);
        clear_hole_saved_targets(self, i);
        let Some(inp) = self.inputs.get_mut(i) else { return };
        match (shell_chain, item, state.as_ref()) {
            (true, Sel::Face { body, index, .. }, Some(st)) => {
                let model = st.body(body);
                inp.items.retain(|pick| {
                    let Sel::Face { body: b, point, .. } = pick else { return true };
                    b != body || !model.is_some_and(|m| solidcraft_engine::doc::tangent_face_chain(m, &[*point]).iter().any(|(f, _)| f == index))
                });
            }
            // A point the path holds twice is in two pairs: the other pair keeps its own.
            _ if inp.ordered_points => {
                if let Kind::Frame(m) = &mut self.kind {
                    m.remove_row(&mut inp.items, row);
                }
            }
            // A place on a face goes alone: the other points picked on that face stay (#24384).
            (_, Sel::Face { .. }, _) if inp.places => inp.items.retain(|x| !selection::same_pick(true, x, item)),
            // Without the model to find the chain in, the row goes on its own.
            _ => {
                inp.items.retain(|x| !gone.iter().any(|g| selection::same_item(x, g)));
                if i == 0 {
                    remove_fillet_picks(s, &mut self.picked_edges, &gone, self.sheet_corners);
                }
            }
        }
        let empty = inp.items.is_empty();
        if empty && self.listed == Some(i) {
            self.listed = None;
        }
        if i == 0 && tracks_profile_selection(&self.kind) {
            self.profile_selection_changed = true;
        }
        if i == 0
            && let Sel::Profile { sketch, .. } = item
        {
            self.profiles_picked_in.insert(*sketch);
        }
        self.list_hover = None;
        self.error = None;
        if matches!(self.kind, Kind::Frame(_)) {
            crate::dialogs_frame::prompt(self);
        }
        self.sync_thread(s);
    }
}

/// A sheet panel stands for its free through-thickness corners only on request.
#[cfg(feature = "solidcore")]
fn sheet_face_corners(s: &Session, sel: &Sel) -> Option<Vec<Sel>> {
    let Sel::Face { body, index, .. } = sel else { return None };
    let state = s.model.state();
    if state.surface_sheets.is_empty() {
        return None;
    }
    let world = crate::open_meshing::session_world(s);
    let placed = world.body(body)?;
    let source = placed.source_name.as_deref().unwrap_or(&placed.name);
    let sheet = state.surface_sheets.iter().find(|sheet| sheet.body == source)?;
    let corners = sheet.panel_corner_edges(&placed.body, *index)?;
    Some(corners.into_iter().map(|(index, point)| Sel::Edge { body: body.clone(), index, point }).collect())
}

#[cfg(not(feature = "solidcore"))]
fn sheet_face_corners(_: &Session, _: &Sel) -> Option<Vec<Sel>> {
    None
}

fn fillet_picks(s: &Session, sel: &Sel, chain: bool, sheet_corners: bool) -> Vec<Sel> {
    if sheet_corners && let Some(corners) = sheet_face_corners(s, sel) {
        return corners;
    }
    fillet_edges(s, sel, chain)
}

/// Keep a whole face pick reversible until one of its corners is removed. Then
/// keep the remaining corners as individual picks, even across option changes.
fn remove_fillet_picks(s: &Session, picks: &mut Vec<Sel>, gone: &[Sel], sheet_corners: bool) {
    let removed = |x: &Sel| gone.iter().any(|g| selection::same_item(x, g));
    let mut remaining = Vec::new();
    picks.retain(|pick| {
        if sheet_corners
            && let Some(edges) = sheet_face_corners(s, pick)
            && edges.iter().any(removed)
        {
            remaining.extend(edges.into_iter().filter(|edge| !removed(edge)));
            return false;
        }
        !removed(pick)
    });
    for edge in remaining {
        if !picks.iter().any(|x| selection::same_item(x, &edge)) {
            picks.push(edge);
        }
    }
}

/// The edges a Fillet or Chamfer pick stands for: its tangent chain when `chain` is on, else
/// the picked edge (both halves of a split circular rim). The chain is the kernel's exact one,
/// the edges the feature rounds: it ends where a concave edge runs on as a convex one, which
/// the display mesh cannot tell.
fn fillet_edges(s: &Session, sel: &Sel, chain: bool) -> Vec<Sel> {
    // A viewport click can land exactly at a shared vertex. Keep the selected edge's
    // identity, but give the command a point on its interior so the engine does not
    // interpret that point as an ambiguous request for every incident edge (#7661, #13155).
    let interior_pick = match sel {
        Sel::Edge { body, index, .. } => crate::open_meshing::session_world(s)
            .body(body)
            .and_then(|b| b.mesh().edges.get(*index).map(|edge| Sel::Edge { body: body.clone(), index: *index, point: polyline_mid(edge) })),
        _ => None,
    };
    let sel = interior_pick.as_ref().unwrap_or(sel);
    let mut picked = crate::viewport::picked_selection(s, sel);
    if chain
        && let Sel::Edge { body, index, point } = sel
        && let Some(b) = crate::open_meshing::session_world(s).body(body)
    {
        let m = b.mesh();
        for i in b.blend_chain(*index, *point) {
            if !picked.iter().any(|x| matches!(x, Sel::Edge { index: j, .. } if *j == i))
                && let Some(e) = m.edges.get(i)
            {
                picked.push(Sel::Edge { body: body.clone(), index: i, point: polyline_mid(e) });
            }
        }
    }
    picked
}

/// What a pick into an input with Tangent Chain on stands for: an edge with every edge that
/// continues it smoothly as a curve, from the model's exact edges
/// ([`solidcraft_engine::doc::ModelBody::curve_chain`]), the pick first; anything else alone.
pub(crate) fn curve_edges(s: &Session, sel: &Sel) -> Vec<Sel> {
    let mut out = vec![sel.clone()];
    if let Sel::Edge { body, index, .. } = sel
        && let Some(b) = crate::open_meshing::session_world(s).body(body)
    {
        let m = b.mesh();
        for i in b.curve_chain(*index) {
            if i != *index
                && let Some(e) = m.edges.get(i)
            {
                out.push(Sel::Edge { body: body.clone(), index: i, point: polyline_mid(e) });
            }
        }
    }
    out
}

/// Keep the pick first for paths. Boundary's first input can form a loop and needs
/// the sketch curves in walking order even when the pick was in the middle.
fn input_curve_chain(s: &Session, sel: &Sel, loop_order: bool) -> Vec<Sel> {
    let mut out = curve_edges(s, sel);
    let (id, source) = match sel {
        Sel::SketchCurve { id, sketch } => (id, sketch.or(s.active_sketch).or_else(|| curves_sketch_in(s, std::slice::from_ref(id), None))),
        Sel::ExternalSketchCurve { id, sketch } => (id, Some(*sketch)),
        _ => return out,
    };
    if let Some(source) = source {
        let state = crate::open_meshing::session_world(s);
        let chain = solidcraft_engine::doc::construct::sketch_curve_chain(&state, source, id);
        // Preserve the active sketch's unnamed picks and Project's external references.
        if loop_order {
            out.clear();
        }
        out.extend(chain.into_iter().filter(|other| loop_order || other != id).map(|id| match sel {
            Sel::SketchCurve { sketch, .. } => Sel::SketchCurve { id, sketch: *sketch },
            _ => Sel::ExternalSketchCurve { id, sketch: source },
        }));
    }
    out
}

/// How close two edge ends are to be one vertex (mm).
const VERTEX_TOLERANCE: f64 = 1e-6;

/// A picked face's edges but its seams and its smooth joins with a round, which leave nothing to
/// fillet. The Fillet dialog asks at every frame, so which edges are smooth is remembered with the
/// body ([`solidcraft_engine::doc::ModelBody::smooth_edges`]).
fn face_round_edges(b: &solidcraft_engine::doc::ModelBody, face: usize) -> Vec<usize> {
    let m = b.mesh();
    let edges: Vec<usize> = m
        .face_edges(u32::try_from(face).unwrap_or(u32::MAX))
        .into_iter()
        .filter(|&e| !m.seams.get(e).copied().unwrap_or(false) && m.edges.get(e).is_some())
        .collect();
    match b.smooth_edges(&edges, |e| m.edges.get(e).map(|p| polyline_mid(p)).unwrap_or_default()) {
        Some(smooth) => edges.into_iter().zip(smooth).filter(|(_, s)| !s).map(|(e, _)| e).collect(),
        None => edges,
    }
}

/// The B-rep edges a Fillet dialog rounds, by body and index: the picked edges, and each edge of a
/// picked face but its seams and smooth joins.
fn fillet_edge_ids(s: &Session, items: &[Sel]) -> Vec<(String, usize)> {
    let st = crate::open_meshing::session_world(s);
    let mut ids: Vec<(String, usize)> = Vec::new();
    for x in items {
        match x {
            Sel::Edge { body, index, .. } => ids.push((body.clone(), *index)),
            Sel::Face { body, index, .. } => {
                if let Some(b) = st.body(body) {
                    for e in face_round_edges(b, *index) {
                        ids.push((body.clone(), e));
                    }
                }
            }
            _ => {}
        }
    }
    ids.sort();
    ids.dedup();
    ids
}

/// The corners of a Fillet dialog's edges where a smooth patch goes (`corner: g2`): each vertex
/// where three or more of the edges meet and every other edge there is rounded too, once.
pub(crate) fn fillet_corners(s: &Session, items: &[Sel]) -> Vec<Vec3> {
    let st = crate::open_meshing::session_world(s);
    let ids = fillet_edge_ids(s, items);
    let mut corners: Vec<Vec3> = Vec::new();
    let mut bodies: Vec<&str> = ids.iter().map(|(b, _)| b.as_str()).collect();
    bodies.dedup();
    for body in bodies {
        let Some(b) = st.body(body) else { continue };
        let m = b.mesh();
        let picked: Vec<usize> = ids.iter().filter(|(x, _)| x == body).map(|(_, e)| *e).collect();
        // An open edge's two ends (a closed one has no vertex to share).
        let ends = |e: usize| m.edges.get(e).and_then(|p| Some((*p.first()?, *p.last()?))).filter(|(a, b)| a.dist(*b) > VERTEX_TOLERANCE);
        let mut meeting: Vec<(Vec3, usize)> = Vec::new();
        for (a, b) in picked.iter().filter_map(|e| ends(*e)) {
            for v in [a, b] {
                match meeting.iter_mut().find(|(c, _)| c.dist(v) < VERTEX_TOLERANCE) {
                    Some((_, n)) => *n += 1,
                    None => meeting.push((v, 1)),
                }
            }
        }
        for (v, n) in meeting {
            let at = |e: &usize| ends(*e).is_some_and(|(a, b)| a.dist(v) < VERTEX_TOLERANCE || b.dist(v) < VERTEX_TOLERANCE);
            let real = |e: &usize| !m.seams.get(*e).copied().unwrap_or(false);
            if n >= 3
                && (0..m.edges.len()).filter(real).filter(at).all(|e| picked.contains(&e))
                && !corners.iter().any(|c| c.dist(v) < VERTEX_TOLERANCE)
            {
                corners.push(v);
            }
        }
    }
    corners
}

/// The least setback the smooth-patch `corners` of a Fillet dialog's edges take with rounds of
/// `radius`: the largest the kernel names at any of them ([`kernel::fillet_least_setback`]; a
/// setback must be more than this). `None` where the kernel names none. Kept per design
/// revision, radius and corners: the kernel blends the corner, and the form asks every frame.
pub(crate) fn fillet_least_setback(ctx: &egui::Context, s: &Session, items: &[Sel], corners: &[Vec3], radius: f64) -> Option<f64> {
    let mut bodies: Vec<String> = fillet_edge_ids(s, items).into_iter().map(|(b, _)| b).collect();
    bodies.dedup();
    let mut key = std::collections::hash_map::DefaultHasher::new();
    (&s.document_id, s.revision, radius.to_bits(), &bodies).hash(&mut key);
    corners.iter().for_each(|c| [c.x, c.y, c.z].map(f64::to_bits).hash(&mut key));
    let key = key.finish();
    let id = egui::Id::unique("fillet_least_setback");
    if let Some((k, least)) = ctx.data(|d| d.get_temp::<(u64, Option<f64>)>(id))
        && k == key
    {
        return least;
    }
    let st = crate::open_meshing::session_world(s);
    let least = bodies
        .iter()
        .filter_map(|b| st.body(b))
        .flat_map(|b| corners.iter().filter_map(|c| solidcraft_engine::doc::kernel::fillet_least_setback(&b.body, *c, radius).ok().flatten()))
        .reduce(f64::max);
    ctx.data_mut(|d| d.insert_temp(id, (key, least)));
    least
}

/// Profiles are indices within one sketch. Only lofts consume sections from several sketches.
/// Keep batch and preselection inputs consistent with successive clicks: the latest sketch wins.
fn retain_profile_list_sketch(kind: &Kind, input: &mut SelInput, sel: &Sel) {
    if matches!(
        kind,
        Kind::Extrude { .. }
            | Kind::Revolve { .. }
            | Kind::Emboss { .. }
            | Kind::Sweep { .. }
            | Kind::Surface(_)
            | Kind::Frame(_)
            | Kind::Sheet(_)
            | Kind::CellGrid(_)
            | Kind::LivingHinge(_)
    ) {
        retain_profile_sketch(kind, input, sel);
    }
}

/// Keep the profile picks of the sketch just picked; lofts retain their separate sections.
fn retain_profile_sketch(kind: &Kind, input: &mut SelInput, sel: &Sel) {
    if let Sel::Profile { sketch, .. } = sel
        // A plugin's profile field takes what is picked; the plugin decides what it accepts.
        && !matches!(kind, Kind::Loft { .. } | Kind::Surface(crate::dialogs_surface::Surf::Loft { .. }) | Kind::PluginPick { .. })
    {
        input.items.retain(|x| !matches!(x, Sel::Profile { sketch: other, .. } if other != sketch));
    }
}

/// The sketch whose drawn profiles Extrude's Invert Selection works on: prefer a newly
/// picked profile, then the last inverted sketch (which survives clearing every profile),
/// then an active sketch or the most recent sketch (#18704).
fn invert_profile_sketch(d: &Dialog, s: &Session) -> Option<u64> {
    if !matches!(d.kind, Kind::Extrude { .. }) || !d.inputs.first().is_some_and(|i| i.accept & PROFILES != 0) {
        return None;
    }
    d.inputs
        .first()?
        .items
        .iter()
        .find_map(|item| match item {
            Sel::Profile { sketch, .. } => Some(*sketch),
            _ => None,
        })
        .or(d.profile_invert_sketch)
        .or(s.active_sketch)
        .or_else(|| s.doc.features.iter().rev().find(|f| matches!(f.kind, FeatureKind::Sketch { .. })).map(|f| f.id))
}

/// Swap picked and unpicked drawn profiles of one sketch, including when no profile is picked.
/// Other input items (for example picked faces) are preserved. The sketch's existing hole and
/// projection rules are shared with the Browser's "pick sketch" action (#18704).
fn invert_extrude_profiles(d: &mut Dialog, s: &Session) -> bool {
    let Some(sketch) = invert_profile_sketch(d, s) else { return false };
    let state = crate::open_meshing::session_world(s);
    let Some(solved) = state.sketch(sketch) else { return false };
    let candidates = drawn_profiles(solved);
    if candidates.is_empty() {
        return false;
    }
    let Some(input) = d.inputs.first_mut() else { return false };
    let selected: Vec<usize> = input
        .items
        .iter()
        .filter_map(|item| match item {
            Sel::Profile { sketch: id, index } if *id == sketch => Some(*index),
            _ => None,
        })
        .collect();
    input.items.retain(|item| !matches!(item, Sel::Profile { sketch: id, .. } if *id == sketch));
    input.items.extend(candidates.into_iter().filter(|index| !selected.contains(index)).map(|index| Sel::Profile { sketch, index }));
    d.profile_invert_sketch = Some(sketch);
    d.profile_selection_changed = true;
    d.active = 0;
    d.awaiting_pick = true;
    d.pick_refused = None;
    d.error = None;
    if let Kind::Extrude { smart, .. } = &mut d.kind {
        smart.profiles_chosen = true;
    }
    d.sync_thread(s);
    true
}

/// The profiles of a sketch that aren't the island inside another profile's hole: a circle in a
/// rectangle gives the rectangle-with-hole and the disc, and taking both would fill the hole.
/// Loops are compared as sets of curve ids, so where a loop starts or which way it runs doesn't matter.
fn outermost_profiles(profiles: &[solidcraft_engine::sketch::Profile]) -> impl Iterator<Item = usize> + '_ {
    let key = |ids: &[String]| {
        let mut v = ids.to_vec();
        v.sort();
        v
    };
    let holes: Vec<Vec<String>> = profiles.iter().flat_map(|p| p.hole_curves.iter().map(|h| key(h))).collect();
    (0..profiles.len()).filter(move |&i| profiles.get(i).is_some_and(|p| !holes.contains(&key(&p.outer_curves))))
}

/// Curves a whole sketch contributes to a path. The sketch row is available even if the sketch
/// itself is hidden. Leave out construction geometry and individual hidden references.
pub(crate) fn sketch_path_curves(s: &Session, id: u64) -> Vec<Sel> {
    let st = crate::open_meshing::session_world(s);
    let Some(ss) = st.sketch(id) else { return Vec::new() };
    let sk = &ss.sketch;
    let shown = solidcraft_engine::view::sketch_curves_visible(sk);
    let planar = sk.curves.iter().zip(shown).filter(|(c, visible)| *visible && !c.construction && !c.centerline && !c.infinite).map(|(c, _)| &c.id);
    let wires = sk.wires.iter().filter(|w| selection::path_wire(sk, w)).map(|w| &w.id);
    planar.chain(wires).map(|curve| selection::curve_pick(curve, id, s.active_sketch)).collect()
}

/// The Profiles picks a whole sketch `id` stands for (`drawn_profiles`); none when it is no sketch.
fn sketch_profiles(s: &Session, id: u64) -> Vec<Sel> {
    if !s.doc.feature(id).is_some_and(|f| matches!(f.kind, FeatureKind::Sketch { .. })) {
        return Vec::new();
    }
    crate::open_meshing::session_world(s)
        .sketch(id)
        .map(|ss| drawn_profiles(ss).into_iter().map(|index| Sel::Profile { sketch: id, index }).collect())
        .unwrap_or_default()
}

/// The profiles of `ss` that make up what was drawn, as `profiles: "all"` takes it (#15521):
/// projected reference geometry (a face's auto-projected edges) only counts when the drawn curves
/// alone make no profile. Drawn profiles are found without the references, so they are not
/// entries of `ss.profiles`; a profile of `ss` is taken when it lies in one of them, which also
/// takes every piece of a drawn region that a projected edge cuts in two.
fn drawn_profiles(ss: &solidcraft_engine::doc::SolvedSketch) -> Vec<usize> {
    let drawn = solidcraft_engine::sketch::find_drawn_profiles(&ss.sketch);
    if drawn.is_empty() {
        return outermost_profiles(&ss.profiles).collect();
    }
    let outermost: Vec<&solidcraft_engine::sketch::Profile> = outermost_profiles(&drawn).filter_map(|i| drawn.get(i)).collect();
    ss.profiles
        .iter()
        .enumerate()
        .filter(|(_, p)| {
            let probe = p.region.interior_point();
            outermost.iter().any(|d| d.contains(probe))
        })
        .map(|(i, _)| i)
        .collect()
}

/// Profiles of the sketch a feature would use, when there is just one: the active sketch's, else
/// the last sketch's while no feature builds from it yet. A used profile (a cube's sketch on its
/// bottom face) is only taken when it is picked.
fn default_profiles(s: &Session) -> Vec<Sel> {
    let sid = s.active_sketch.or_else(|| {
        s.doc.features.iter().rev().find(|f| matches!(f.kind, FeatureKind::Sketch { .. })).map(|f| f.id).filter(|&id| !profiles_used(s, id))
    });
    sid.map(|id| single_profile(s, id)).unwrap_or_default()
}

fn single_profile(s: &Session, sketch: u64) -> Vec<Sel> {
    match crate::open_meshing::session_world(s).sketch(sketch).map(|ss| ss.profiles.len()) {
        Some(1) => vec![Sel::Profile { sketch, index: 0 }],
        _ => Vec::new(),
    }
}

/// The sketch point (its sketch and id) a Single hole's face place `x` sits on: the one it was
/// opened at, else a point a shown sketch shows exactly there (where a pick snapped to it).
fn single_hole_point(app: &SolveApp, d: &Dialog, x: &Sel) -> Option<(u64, String)> {
    let Sel::Face { point, .. } = x else { return None };
    single_point_at(app, &d.extra, *point)
}

/// [`single_hole_point`] for the place `point`, with the dialog's `extra` that may name the point
/// it opened at (the Hardware dialog places the same way).
pub(crate) fn single_point_at(app: &SolveApp, extra: &serde_json::Map<String, Value>, point: Vec3) -> Option<(u64, String)> {
    if let Some(k) = extra.get("single_point").filter(|k| k["point"] == pt3(point)) {
        return Some((k["sketch"].as_u64()?, k["id"].as_str()?.to_string()));
    }
    let st = crate::open_meshing::session_world(&app.session);
    crate::viewport::visible_sketches(app).into_iter().find_map(|sid| {
        let ss = st.sketch(sid)?;
        let shown = SnapPoints::of(&ss.sketch);
        let p = ss.sketch.points.iter().find(|p| shown.takes(p) && ss.plane.to_world(p.pos).dist(point) < 1e-9)?;
        Some((sid, p.id.clone()))
    })
}

/// A selected drawn wire node, distinguished from an ordinary planar sketch point.
fn is_wire_point(s: &Session, sel: &Sel) -> bool {
    let Sel::SketchPoint { id } = sel else { return false };
    let Some((sketch, point)) = id.split_once(':') else { return false };
    let Ok(sketch) = sketch.parse::<u64>() else { return false };
    let Some((wire, index)) = point.rsplit_once(':') else { return false };
    index.parse::<usize>().is_ok() && s.model.state().sketch(sketch).is_some_and(|ss| ss.sketch.wire_index(wire).is_some())
}

/// Does an input take face places that snap to sketch points on the face (the Single hole's)?
/// Not one that takes profiles: a loft's faces and sketch points are sections, each as picked.
pub(crate) fn snaps_to_points(accept: Accept) -> bool {
    accept & selection::POINTS != 0 && accept & PLANAR_FACES != 0 && accept & PROFILES == 0
}

/// Which of a sketch's points a face place snaps to (the Single hole's): the points of geometry
/// the sketch shows. Not generated offset nodes or a text outline's points, which are never drawn or picked on their own
/// (as `view::sketch_point_visible` has it), nor projected points while the sketch hides
/// projected geometry (Show Projected off), whose curves aren't picked either. Hidden sketches
/// offer no points at all. Show Points doesn't count: it only hides the markers of the sketch
/// being edited, and a finished sketch's circle centres are snapped to without markers.
pub(crate) struct SnapPoints<'a> {
    /// Show Projected is off: no linked point is taken.
    hide_linked: bool,
    shown: solidcraft_engine::view::SketchPointVisibility<'a>,
}

impl<'a> SnapPoints<'a> {
    pub(crate) fn of(sk: &'a solidcraft_engine::sketch::Sketch) -> Self {
        Self { hide_linked: sk.view.hide_projected, shown: solidcraft_engine::view::SketchPointVisibility::new(sk) }
    }

    /// Does a face place snap to point `p` of the sketch?
    pub(crate) fn takes(&self, p: &solidcraft_engine::sketch::SPoint) -> bool {
        self.shown.takes(p) && !(self.hide_linked && p.link.is_some())
    }
}

/// How near a sketch point must be to a face to lie on it: a micrometre, wherever the part is (a
/// planar face's triangles lie in its plane), by the true distance ([`triangle_dist`]).
const ON_FACE: f64 = 1e-3;

/// The distance from `p` to the triangle `abc`, exactly: from its plane when `p` is over it,
/// otherwise from its nearest side. (`preview::point_triangle_dist` takes a point just past a
/// side for one over the triangle, with an absolute tolerance that is wide for a sliver.)
fn triangle_dist(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> f64 {
    let sides = [(a, b), (b, c), (c, a)];
    let to_sides = || sides.iter().map(|(u, v)| p.dist_to_segment(*u, *v)).fold(f64::INFINITY, f64::min);
    // However small the triangle: only one without area (or not finite) has no plane.
    let n = (b - a).cross(c - a);
    let len = n.len();
    if !(len > 0.0 && len.is_finite()) {
        return to_sides();
    }
    let unit = n / len;
    let h = (p - a).dot(unit);
    let q = p - unit * h;
    if sides.iter().all(|(u, v)| (*v - *u).cross(q - *u).dot(unit) >= 0.0) { h.abs() } else { to_sides() }
}

/// The most point-in-triangle tests one pick makes for the snap. Points past it aren't snapped
/// to (the face as picked still is), so no sketch, however dense, can stall the viewport.
const SNAP_BUDGET: usize = 1 << 18;

#[cfg(test)]
thread_local! {
    /// A smaller [`SNAP_BUDGET`] for a test that runs it out.
    static TEST_BUDGET: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Run the snap with a budget of `n` tests per pick on this thread (`None`: [`SNAP_BUDGET`]).
#[cfg(test)]
pub(crate) fn set_snap_budget(n: Option<usize>) {
    TEST_BUDGET.with(|b| b.set(n));
}

fn snap_budget() -> usize {
    #[cfg(test)]
    if let Some(n) = TEST_BUDGET.with(std::cell::Cell::get) {
        return n;
    }
    SNAP_BUDGET
}

/// The face under the cursor, looked up once for all the sketch points one pick offers a face
/// place to (the Single hole's snap): whether it is planar, its plane, and those of its
/// triangles near the points on that plane, with their bounding boxes. A dense sketch over a
/// finely tessellated part costs one planarity lookup and one pass over the body's triangles per
/// pick; then a point off the plane is turned down at once, and a point on it is tested against
/// the face's triangles near the cursor, within [`SNAP_BUDGET`] tests in all.
pub(crate) struct FaceSnap {
    body: String,
    face: usize,
    /// A point of the plane, its unit normal, and how far a point on the face may be from it
    /// (the triangles' own distance plus [`ON_FACE`]); `None` when the face isn't planar.
    plane: Option<(Vec3, Vec3, f64)>,
    tris: Vec<([Vec3; 3], Aabb3)>,
    /// Point-in-triangle tests left for this pick.
    budget: std::cell::Cell<usize>,
}

impl FaceSnap {
    /// Face `face` of `body`, for sketch points at `near` (in the world).
    fn new(s: &Session, body: &str, face: usize, near: &[Vec3]) -> FaceSnap {
        let mut snap = FaceSnap { body: body.to_string(), face, plane: None, tris: Vec::new(), budget: std::cell::Cell::new(snap_budget()) };
        let st = crate::open_meshing::session_world(s);
        let (Some((origin, normal)), Some(b)) = (planar_face(s, body, face), st.body(body)) else { return snap };
        let m = b.mesh();
        #[cfg(test)]
        SNAP_WORK.with(|w| w.set((w.get().0, w.get().1 + m.triangles.len())));
        let tris: Vec<[Vec3; 3]> = m.triangles.iter().zip(&m.tri_face).filter(|(_, f)| **f as usize == face).filter_map(|(t, _)| m.tri(t)).collect();
        // Anything within ON_FACE of a triangle is within this of the plane.
        let stray = tris.iter().flatten().map(|v| (*v - origin).dot(normal).abs()).fold(0.0, f64::max);
        let plane = (origin, normal, stray + ON_FACE);
        let mut region = Aabb3::EMPTY;
        for p in near.iter().filter(|p| near_plane(plane, **p)) {
            region.add(*p);
        }
        snap.tris = tris
            .into_iter()
            .map(|t| {
                let mut b = Aabb3::EMPTY;
                t.iter().for_each(|v| b.add(*v));
                (t, b)
            })
            .filter(|(_, b)| boxes_meet(b, &region, ON_FACE))
            .collect();
        snap.plane = Some(plane);
        snap
    }

    /// Is face `face` of `body` planar, when it is this snap's face?
    fn planar(&self, body: &str, face: usize) -> Option<bool> {
        (self.face == face && self.body == body).then_some(self.plane.is_some())
    }

    /// The face place at `p` (one of the points the snap was made for), when `p` lies on the face.
    fn place_at(&self, p: Vec3) -> Option<Sel> {
        let plane = self.plane?;
        if !(p.is_finite() && near_plane(plane, p)) {
            return None;
        }
        let at = Aabb3 { min: p, max: p };
        for ([a, b, c], bb) in &self.tris {
            let left = self.budget.get();
            if left == 0 {
                return None;
            }
            self.budget.set(left - 1);
            #[cfg(test)]
            SNAP_WORK.with(|w| w.set((w.get().0, w.get().1 + 1)));
            if boxes_meet(bb, &at, ON_FACE) && triangle_dist(p, *a, *b, *c) < ON_FACE {
                return Some(Sel::Face { body: self.body.clone(), index: self.face, point: p });
            }
        }
        None
    }
}

/// Is `p` within reach of the plane (a point of it, unit normal, reach)?
fn near_plane((origin, normal, reach): (Vec3, Vec3, f64), p: Vec3) -> bool {
    (p - origin).dot(normal).abs() <= reach
}

/// Do boxes `a` and `b` meet once `b` is grown by `pad` on every side?
fn boxes_meet(a: &Aabb3, b: &Aabb3, pad: f64) -> bool {
    a.min.x <= b.max.x + pad
        && b.min.x - pad <= a.max.x
        && a.min.y <= b.max.y + pad
        && b.min.y - pad <= a.max.y
        && a.min.z <= b.max.z + pad
        && b.min.z - pad <= a.max.z
}

#[cfg(test)]
thread_local! {
    /// Planar face lookups that measured a body's mesh, and triangles the snap looked at, on
    /// this thread: tests bound the work of a pick with them.
    static SNAP_WORK: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

/// (planar face lookups, triangles the snap looked at) on this thread since the last call.
#[cfg(test)]
pub(crate) fn take_snap_work() -> (usize, usize) {
    SNAP_WORK.with(|w| w.replace((0, 0)))
}

#[cfg(test)]
mod face_snap_tests {
    use super::*;

    /// A planar face's plane is found once per model state: an open Section Analysis on a face
    /// asks for it several times a frame, and each lookup tessellates the body.
    #[test]
    fn a_planar_face_is_looked_up_once_per_model_state() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length":40,"width":30,"height":20})).unwrap();
        let top = |s: &Session| {
            let st = s.world_state().unwrap();
            let b = st.bodies.first().unwrap();
            let faces = b.body.faces(1e-3).unwrap();
            let f = faces.iter().max_by(|a, b| a.centroid.z.total_cmp(&b.centroid.z)).unwrap();
            (b.name.clone(), f.index)
        };
        let (body, face) = top(&s);
        take_snap_work();
        let first = planar_face(&s, &body, face).expect("the top face is planar");
        for _ in 0..5 {
            assert_eq!(planar_face(&s, &body, face), Some(first));
        }
        assert_eq!(take_snap_work().0, 0, "a plane is planar by its surface: nothing is meshed");
        assert!((first.0.z - 20.0).abs() < 1e-9 && (first.1 - Vec3::Z).len() < 1e-9, "{first:?}");

        // A changed model is looked at again.
        s.execute("solid.box", &json!({"length":10,"width":10,"height":50,"operation":"join"})).unwrap();
        let (body, face) = top(&s);
        let again = planar_face(&s, &body, face).expect("the new top face is planar");
        assert_eq!(take_snap_work().0, 0);
        assert!((again.0.z - 50.0).abs() < 1e-9, "{again:?}");
    }

    /// Hovering the faces of a body while New Sketch waits for a plane does not tessellate the
    /// body once per face: planes and flat B-spline faces are planar by their surfaces, curved
    /// ones are not. Before, each face not among the last 8 looked up meshed the whole body,
    /// seconds a face for a large imported body with many B-spline faces. Every face the mesh
    /// takes as planar is still taken, with the same normal.
    #[test]
    fn hovering_many_faces_for_a_sketch_plane_does_not_tessellate_per_face() {
        let mut h = crate::scenario::Harness::new();
        for (name, z, [x, y]) in [("S0", 0, [10, 6]), ("S1", 10, [8, 5]), ("S2", 20, [6, 4])] {
            h.app.run("sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name})).unwrap();
            h.app.run("sketch.rectangle.two_point", json!({"p0": [-x, -y], "p1": [x, y]})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
        }
        h.app.run("solid.loft", json!({"sections": [{"sketch": "S0"}, {"sketch": "S1"}, {"sketch": "S2"}], "body_name": "L3"})).unwrap();
        h.app.run("solid.cylinder", json!({"base": [0, 0, 20], "radius": 2, "height": 5, "operation": "join"})).unwrap();
        h.app.run("solid.cylinder", json!({"base": [4, 0, -1], "radius": 1, "height": 30, "operation": "cut"})).unwrap();
        let faces = h.app.session.world_state().unwrap().body("L3").unwrap().body.faces(1e-3).unwrap();
        assert!(faces.len() > 8, "more faces than the old cache held: {}", faces.len());
        let curved = faces.iter().filter(|f| f.plane_normal.is_none()).count();
        assert_eq!(curved, 2, "the boss's wall and the hole's wall");

        h.app.start("sketch.create");
        take_snap_work();
        let d = h.app.dialog.as_ref().unwrap();
        for _ in 0..2 {
            for f in &faces {
                let hit = Hit::Face { body: "L3".into(), index: f.index, point: f.centroid };
                let picked = d.candidate_on(&h.app.session, &hit, None);
                assert_eq!(picked.is_some(), f.plane_normal.is_some(), "face {} ({:?})", f.index, f.centroid);
            }
        }
        let tessellations = take_snap_work().0;
        assert!(tessellations <= 1, "{tessellations} tessellations for {} faces hovered twice", faces.len());

        for f in &faces {
            let exact = planar_face(&h.app.session, "L3", f.index);
            match (f.plane_normal, exact) {
                (Some(mesh), Some((origin, normal))) => {
                    assert!(normal.dot(mesh) > 1.0 - 1e-9, "face {}: {normal:?} vs the mesh's {mesh:?}", f.index);
                    assert!((f.centroid - origin).dot(normal).abs() < 1e-6, "face {}: the centroid is on its plane", f.index);
                }
                (None, None) => {}
                (mesh, exact) => panic!("face {}: the mesh says {mesh:?}, the lookup {exact:?}", f.index),
            }
        }
    }

    /// Hovering a cone and blends for New Sketch must not mesh the body (a whole-body mesh froze
    /// the window on large parts), and each face is planar exactly when the mesh says so.
    #[test]
    fn hovering_cones_and_blends_for_a_sketch_plane_meshes_nothing() {
        use solidcraft_kernel::api::record::brep::Surface;
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.cylinder", json!({"base": [0, 0, 0], "radius": 10, "height": 20, "body_name": "C"})).unwrap();
        h.app.run("solid.chamfer", json!({"body": "C", "edges": [[10, 0, 20]], "distance": 2})).unwrap();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [30, 30, 0], "body_name": "B"})).unwrap();
        h.app.run("solid.fillet", json!({"body": "B", "edges": [[70, 45, 20], [50, 60, 20], [70, 60, 10]], "radius": 3})).unwrap();

        let kinds = |name: &str| -> Vec<&'static str> {
            let st = h.app.session.world_state().unwrap();
            let b = st.body(name).unwrap();
            b.body
                .try_record()
                .unwrap()
                .faces
                .iter()
                .map(|f| match f.surface {
                    Surface::Cone { .. } => "cone",
                    Surface::Blend { .. } => "blend",
                    Surface::Sweep { .. } => "sweep",
                    Surface::BallPatch { .. } => "ball",
                    Surface::PlacedRevolution { .. } => "revolution",
                    _ => "other",
                })
                .collect()
        };
        assert!(kinds("C").contains(&"cone"), "the chamfer is a cone: {:?}", kinds("C"));
        let corner = kinds("B");
        assert!(corner.iter().any(|k| matches!(*k, "blend" | "ball")), "the rounded corner has a blend: {corner:?}");

        h.app.start("sketch.create");
        take_snap_work();
        let d = h.app.dialog.as_ref().unwrap();
        let mut seen = Vec::new();
        for name in ["C", "B"] {
            let faces = h.app.session.world_state().unwrap().body(name).unwrap().body.faces(1e-3).unwrap();
            // The second pass reads the planar face cache.
            for _ in 0..2 {
                for f in faces.iter() {
                    let hit = Hit::Face { body: name.into(), index: f.index, point: f.centroid };
                    let picked = d.candidate_on(&h.app.session, &hit, None);
                    assert_eq!(picked.is_some(), f.plane_normal.is_some(), "{name} face {} ({:?})", f.index, f.centroid);
                }
            }
            seen.push((name, faces));
        }
        assert_eq!(take_snap_work().0, 0, "a B-rep face is decided by its exact surface: nothing is meshed");

        for (name, faces) in &seen {
            for f in faces.iter() {
                match (f.plane_normal, sketch_plane_face(&h.app.session, name, f.index)) {
                    (Some(mesh), Some((origin, normal))) => {
                        assert!(normal.dot(mesh) > 1.0 - 1e-9, "{name} face {}: {normal:?} vs the mesh's {mesh:?}", f.index);
                        assert!((f.centroid - origin).dot(normal).abs() < 1e-6, "{name} face {}: the centroid is on its plane", f.index);
                    }
                    (None, None) => {}
                    (mesh, exact) => panic!("{name} face {}: the mesh says {mesh:?}, the lookup {exact:?}", f.index),
                }
            }
        }
    }

    #[test]
    fn a_point_more_than_a_micrometre_off_a_sliver_is_off_the_face() {
        // A triangle with half-micrometre legs. Points 2 µm below its lower side and 1.6 µm past
        // its long side get past `preview::point_triangle_dist`'s inside test (an absolute
        // tolerance); the snap goes by the true distance and turns them down. Points on a side,
        // or half a micrometre beyond one, are on the face.
        let (a, b, c) = (Vec3::ZERO, Vec3::new(5e-4, 0.0, 0.0), Vec3::new(0.0, 5e-4, 0.0));
        let out = Vec3::new(1.0, 1.0, 0.0) * std::f64::consts::FRAC_1_SQRT_2;
        let mid = Vec3::new(2.5e-4, 2.5e-4, 0.0);
        let off = [Vec3::new(2.5e-4, -2e-3, 0.0), Vec3::new(1.4e-3, 1.4e-3, 0.0)];
        let on = [mid, mid + out * 5e-4, Vec3::new(1e-4, -5e-4, 0.0), Vec3::new(1e-4, 1e-4, 5e-4)];
        let mut bb = Aabb3::EMPTY;
        [a, b, c].into_iter().for_each(|v| bb.add(v));
        let snap = FaceSnap {
            body: "Body1".into(),
            face: 0,
            plane: Some((Vec3::ZERO, Vec3::Z, ON_FACE)),
            tris: vec![([a, b, c], bb)],
            budget: std::cell::Cell::new(SNAP_BUDGET),
        };
        for p in off {
            assert!(crate::preview::point_triangle_dist(p, a, b, c) < ON_FACE, "the inside test alone takes {p:?}");
            assert!(triangle_dist(p, a, b, c) > 1.5e-3, "{p:?}");
            assert_eq!(snap.place_at(p), None, "{p:?}");
        }
        for p in on {
            assert_eq!(snap.place_at(p), Some(Sel::Face { body: "Body1".into(), index: 0, point: p }), "{p:?}");
        }
    }

    #[test]
    fn the_distance_to_a_tiny_triangle_is_from_its_plane_over_it() {
        // Legs of 20 nm: the triangle still has a plane, and a point just under a micrometre
        // above it is that far from it (not from its nearest side), so it is on the face. A
        // triangle without area is measured from its sides; nothing here panics on non-finite input.
        let (a, b, c) = (Vec3::ZERO, Vec3::new(2e-5, 0.0, 0.0), Vec3::new(0.0, 2e-5, 0.0));
        let p = Vec3::new(5e-6, 5e-6, 0.99999e-3);
        assert!((triangle_dist(p, a, b, c) - 0.99999e-3).abs() < 1e-12, "{}", triangle_dist(p, a, b, c));
        assert!((triangle_dist(Vec3::new(0.0, 3.0, 4.0), a, b, b) - 5.0).abs() < 1e-9, "a triangle without area");
        let far = |d: f64| d.is_nan() || d >= ON_FACE;
        assert!(far(triangle_dist(Vec3::new(f64::NAN, 0.0, 0.0), a, b, c)), "a point that isn't finite is never near");
        assert!(far(triangle_dist(p, a, b, Vec3::new(f64::INFINITY, 0.0, 0.0))), "nor is a triangle that isn't finite");
    }
}

/// Does a feature build from this sketch's profiles (extrude, revolve, sweep, loft, emboss…)?
fn profiles_used(s: &Session, sketch: u64) -> bool {
    s.doc.features.iter().any(|f| f.kind.profile_sels().iter().any(|(id, _)| *id == sketch))
}

/// The plane of a planar body face: (point on it, unit normal).
/// The body edge a sketch curve lies on from end to end, if any: a sketch on a face draws its
/// lines over the face's edges.
fn sketch_curve_edge(s: &Session, sel: &Sel) -> Option<Sel> {
    let (sketch, id) = match sel {
        Sel::SketchCurve { id, sketch } => ((*sketch).or(s.active_sketch)?, id),
        Sel::ExternalSketchCurve { sketch, id } => (*sketch, id),
        _ => return None,
    };
    let st = crate::open_meshing::session_world(s);
    let ss = st.sketch(sketch)?;
    let segs = ss.sketch.segs(ss.sketch.curve_index(id)?);
    let (a, b) = (ss.plane.to_world(segs.first()?.start()), ss.plane.to_world(segs.last()?.end()));
    let mid = ss.plane.to_world(segs.get(segs.len() / 2)?.mid());
    // Display edges are polylines: allow a curved edge's chords their sag.
    let tol = (a.dist(mid).max(b.dist(mid)) * 1e-2).max(1e-6);
    let near = |p: Vec3, pts: &[Vec3]| {
        pts.windows(2)
            .filter_map(|w| {
                let (Some(u), Some(v)) = (w.first(), w.get(1)) else { return None };
                let uv = *v - *u;
                let l2 = uv.dot(uv);
                let t = if l2 > 0.0 { ((p - *u).dot(uv) / l2).clamp(0.0, 1.0) } else { 0.0 };
                Some((*u + uv * t).dist(p))
            })
            .fold(f64::INFINITY, f64::min)
    };
    let mut best: Option<(f64, Sel)> = None;
    for body in &st.bodies {
        let (m, place) = body.mesh_in_place();
        for (index, e) in m.edges.iter().enumerate() {
            if !m.edge_pickable(index) {
                continue;
            }
            let pts: Vec<Vec3> = e.iter().map(|p| solidcraft_engine::doc::apply_point(&place, *p)).collect();
            let (Some(p), Some(q)) = (pts.first(), pts.last()) else { continue };
            if !((p.dist(a) < tol && q.dist(b) < tol) || (p.dist(b) < tol && q.dist(a) < tol)) {
                continue;
            }
            let off = near(mid, &pts);
            if off < tol && best.as_ref().is_none_or(|(d, _)| off < *d) {
                best = Some((off, Sel::Edge { body: body.name.clone(), index, point: crate::selection::polyline_mid(&pts) }));
            }
        }
    }
    best.map(|(_, e)| e)
}

/// The plane of planar face `face` of `body`: a point on it and its normal, out of the material.
/// Planes and B-spline faces go by their exact surfaces ([`Body::planar_face`]), and a cylinder,
/// sphere or torus is curved, so hovering the faces of a large imported body tessellates nothing.
/// Only a mesh body's face, or a surface of another kind, is judged by the mesh, measured once
/// per body geometry ([`ModelBody::joint_faces`]).
///
/// [`Body::planar_face`]: solidcraft_engine::kernel::Body::planar_face
/// [`ModelBody::joint_faces`]: solidcraft_engine::doc::ModelBody::joint_faces
pub fn planar_face(s: &Session, body: &str, face: usize) -> Option<(Vec3, Vec3)> {
    let st = crate::open_meshing::session_world(s);
    let key = (body.to_string(), face);
    let known = FACE_PLANES.with(|c| {
        let c = c.borrow();
        if std::ptr::eq(c.0.as_ptr(), std::sync::Arc::as_ptr(&st)) { c.1.get(&key).copied() } else { None }
    });
    if let Some(found) = known {
        return found;
    }
    let found = st.body(body).and_then(|b| face_plane(b, face));
    FACE_PLANES.with(|c| {
        let mut c = c.borrow_mut();
        if !std::ptr::eq(c.0.as_ptr(), std::sync::Arc::as_ptr(&st)) {
            *c = (std::sync::Arc::downgrade(&st), std::collections::HashMap::new());
        }
        c.1.insert(key, found);
    });
    found
}

/// [`planar_face`] of one body, without the cache.
fn face_plane(b: &solidcraft_engine::doc::ModelBody, face: usize) -> Option<(Vec3, Vec3)> {
    use solidcraft_kernel::api::record::brep::Surface;
    if let Some(plane) = b.body.planar_face(face) {
        return Some((plane.origin, plane.normal()));
    }
    let surface = if b.body.is_mesh() { None } else { b.body.try_record().ok().and_then(|r| r.faces.get(face)).map(|f| &f.surface) };
    match surface {
        // Exact: a plane the kernel turned down is degenerate, and a B-spline face is flat
        // only when the kernel finds it so.
        Some(
            Surface::Plane { .. }
            | Surface::PlaneThrough { .. }
            | Surface::Spline { .. }
            | Surface::RationalSpline { .. }
            | Surface::Cylinder { .. }
            | Surface::Sphere { .. }
            | Surface::Torus { .. },
        ) => None,
        _ => {
            #[cfg(test)]
            SNAP_WORK.with(|w| w.set((w.get().0 + 1, w.get().1)));
            let faces = b.joint_faces().ok()?;
            let f = faces.iter().find(|f| f.index == face)?;
            Some((f.centroid, f.plane_normal?))
        }
    }
}

/// The plane of face `face` of `body` for a New Sketch plane: [`planar_face`], except that a
/// blend or a revolution is flat when the kernel finds it so ([`Body::sketch_plane_of_face`]).
/// Only New Sketch's picker asks this; the other inputs keep [`planar_face`]. A stop or re-entry
/// of the kernel is not kept.
///
/// [`Body::sketch_plane_of_face`]: solidcraft_engine::kernel::Body::sketch_plane_of_face
pub(crate) fn sketch_plane_face(s: &Session, body: &str, face: usize) -> Option<(Vec3, Vec3)> {
    let st = crate::open_meshing::session_world(s);
    let key = (body.to_string(), face);
    let known = SKETCH_PLANES.with(|c| {
        let c = c.borrow();
        if std::ptr::eq(c.0.as_ptr(), std::sync::Arc::as_ptr(&st)) { c.1.get(&key).copied() } else { None }
    });
    if let Some(found) = known {
        return found;
    }
    // Undecided (the kernel was stopped or re-entered): answer None without keeping it.
    let found = st.body(body).map_or(Some(None), |b| sketch_plane(b, face))?;
    SKETCH_PLANES.with(|c| {
        let mut c = c.borrow_mut();
        if !std::ptr::eq(c.0.as_ptr(), std::sync::Arc::as_ptr(&st)) {
            *c = (std::sync::Arc::downgrade(&st), std::collections::HashMap::new());
        }
        c.1.insert(key, found);
    });
    found
}

/// [`sketch_plane_face`] of one body, without the cache. The outer `None` is an undecided answer.
fn sketch_plane(b: &solidcraft_engine::doc::ModelBody, face: usize) -> Option<Option<(Vec3, Vec3)>> {
    if b.body.is_mesh() {
        return Some(face_plane(b, face));
    }
    match b.body.sketch_plane_of_face(face) {
        solidcraft_engine::kernel::SketchPlane::Flat(plane) => Some(Some((plane.origin, plane.normal()))),
        solidcraft_engine::kernel::SketchPlane::NotFlat => Some(None),
        solidcraft_engine::kernel::SketchPlane::Undecided => None,
    }
}

/// The fillet, chamfer or vertex chamfer feature whose blend a body face is (a piece or copy of one too).
pub fn blend_feature(s: &Session, body: &str, face: usize) -> Option<u64> {
    use solidcraft_engine::doc::persistent_name;
    let st = crate::open_meshing::session_world(s);
    let b = st.body(body)?;
    let names = solidcraft_engine::doc::naming::face_names(b);
    let name = names.get(face).filter(|n| persistent_name::is_blend(n))?;
    let f = s.doc.feature(persistent_name::made_by(name)?)?;
    matches!(f.kind, FeatureKind::Fillet { .. } | FeatureKind::Chamfer { .. } | FeatureKind::VertexChamfer { .. }).then_some(f.id)
}

thread_local! {
    /// The faces looked up in one model state, with that state (held weakly: its pointer stays
    /// its own, and a closed design's model is freed). A B-spline face's flatness is a kernel
    /// query, and an open Section Analysis on a face asks for its plane several times a frame.
    #[allow(clippy::type_complexity)]
    static FACE_PLANES: std::cell::RefCell<(
        std::sync::Weak<solidcraft_engine::doc::ModelState>,
        std::collections::HashMap<(String, usize), Option<(Vec3, Vec3)>>,
    )> = std::cell::RefCell::new((std::sync::Weak::new(), std::collections::HashMap::new()));
    /// [`sketch_plane_face`]'s faces, kept apart from [`FACE_PLANES`]: the two answer a blend or
    /// revolution differently.
    #[allow(clippy::type_complexity)]
    static SKETCH_PLANES: std::cell::RefCell<(
        std::sync::Weak<solidcraft_engine::doc::ModelState>,
        std::collections::HashMap<(String, usize), Option<(Vec3, Vec3)>>,
    )> = std::cell::RefCell::new((std::sync::Weak::new(), std::collections::HashMap::new()));
}

/// A plane input as a command parameter: an origin/construction plane name or a face plane.
pub(crate) fn plane_value(s: &Session, sel: Option<&Sel>) -> Option<Value> {
    match sel? {
        Sel::Plane { name, feature } => Some(json!(Sel::pick_key(name, *feature))),
        Sel::Face { body, index, point } => {
            let (_, n) = planar_face(s, body, *index)?;
            Some(json!({"origin": pt(*point), "normal": pt(n)}))
        }
        _ => None,
    }
}

/// Put non-empty optional values into the parameters.
pub(crate) fn put(p: &mut Value, list: &[(&str, &str)]) {
    for (k, v) in list {
        if !v.trim().is_empty() {
            p[*k] = json!(v);
        }
    }
}

fn tr(text: &str) -> &str {
    solidcraft_ui_text::tr_label(text)
}

/// The dialog's heading for `k`: a message id or label the header translates.
fn title(k: &Kind) -> &'static str {
    match k {
        Kind::Sketch => "CREATE SKETCH",
        Kind::SketchIntersect { .. } => "INTERSECT",
        Kind::SketchProject { .. } => "PROJECT",
        Kind::Extrude { .. } => "EXTRUDE",
        Kind::Revolve { .. } => "REVOLVE",
        Kind::Fillet { chamfer: false, .. } => "FILLET",
        Kind::Fillet { chamfer: true, .. } => "CHAMFER",
        Kind::Mirror => "MIRROR",
        Kind::Measure { .. } => "MEASURE",
        Kind::Material { .. } => "PHYSICAL MATERIAL",
        Kind::Midplane => "MIDPLANE",
        Kind::MeshConvert { .. } => "CONVERT MESH",
        Kind::MeshReduce { .. } => "REDUCE MESH",
        Kind::MeshSectionStack { .. } => "SECTION STACK",
        Kind::Construct { title, .. } => title,
        Kind::ConstructAuto { command: "construct.plane", .. } => "cmd.construct.plane",
        Kind::ConstructAuto { command: "construct.axis", .. } => "cmd.construct.axis",
        Kind::ConstructAuto { .. } => "cmd.construct.point",
        Kind::PathPlane { .. } => "PLANE ALONG PATH",
        Kind::Rib { web: false, .. } => "RIB",
        Kind::Rib { web: true, .. } => "WEB",
        Kind::ReplaceFace => "REPLACE FACE",
        Kind::DeleteFaces { .. } => "DELETE FACE",
        Kind::Align { .. } => "ALIGN",
        Kind::ScanAlign(_) => "scan_align.title",
        Kind::BoundaryFill { .. } => "BOUNDARY FILL",
        Kind::Remove => "REMOVE",
        Kind::ChatContext => "PICK CONTEXT",
        Kind::PluginPick { .. } => "PLUGIN",
        Kind::PathPattern { .. } => "PATTERN ON PATH",
        Kind::Split { .. } => "SPLIT BODY",
        Kind::Thread { .. } => "THREAD",
        Kind::Section { .. } => "SECTION ANALYSIS",
        Kind::PatternRect { .. } => "RECTANGULAR PATTERN",
        Kind::PatternCirc { .. } => "CIRCULAR PATTERN",
        Kind::Loft { .. } => "LOFT",
        Kind::Sweep { .. } => "SWEEP",
        Kind::Move { .. } => "MOVE",
        Kind::TransformFace { .. } => "cmd.solid_transform_face",
        Kind::Hole { .. } => "HOLE",
        Kind::Primitive { cmd, .. } => match *cmd {
            "solid.box" => "BOX",
            "solid.cylinder" => "CYLINDER",
            "solid.sphere" => "SPHERE",
            "solid.coil" => "COIL",
            "solid.cone" => "CONE",
            "solid.wedge" => "ui.wedge_title",
            _ => "TORUS",
        },
        Kind::Combine { .. } => "COMBINE",
        Kind::FingerJoint { .. } => "cmd.solid.finger_joint",
        Kind::EditParam { .. } => "EDIT DIMENSION",
        Kind::Rename { .. } => "RENAME",
        Kind::RenameGroup { .. } => "RENAME GROUP",
        Kind::ConfirmDelete { .. } => "DELETE FEATURE",
        Kind::Assembly(k) => k.title(),
        Kind::Sheet(k) => k.title(),
        Kind::Surface(k) => k.title(),
        Kind::SaveMesh(_) => "SAVE AS MESH",
        Kind::UrdfExport(_) => "Export URDF",
        Kind::SdfExport(_) => "cmd.file.export_sdf",
        Kind::StepExport { .. } => "cmd.file.export_step",
        Kind::Package(_) => "cmd.file.package",
        Kind::ViewDxf { .. } => "Export Current View as DXF",
        Kind::ViewNavigator(_) => "CUSTOM VIEW NAVIGATOR",
        Kind::InsertDrawing(p) => crate::dialogs_insert_drawing::title(p),
        Kind::InsertAirfoil(_) => crate::dialogs_insert_airfoil::title(),
        Kind::Gear(g) => crate::dialogs_gear::title(g),
        Kind::ShaftSpline(_) => crate::dialogs_shaft_spline::title(),
        Kind::InsertDesign(_) => crate::dialogs_insert_design::title(),
        Kind::Plastic(k) => k.title(),
        Kind::Frame(_) => "FRAME MEMBER",
        Kind::EndCap(_) => "ui.end_cap_title",
        Kind::EndPlate(_) => "ui.end_plate_title",
        Kind::Weld(_) => "cmd.weld.create",
        Kind::Dogbone(_) => "ui.dogbone_title",
        Kind::TabSlot(_) => "ui.tab_slot_title",
        Kind::CellGrid(_) => "ui.cell_grid_title",
        Kind::LivingHinge(_) => "ui.living_hinge_title",
        Kind::RotateMember(_) => "ui.rotate_member_title",
        Kind::FrameTrim(_) => "TRIM/EXTEND",
        Kind::Gusset(_) => "ui.gusset_title",
        Kind::FramePlate(_) => "ui.mounting_plate_title",
        Kind::CapturePosition(_) => "ui.capture_position_title",
        Kind::Appearance(_) => "APPEARANCE",
        Kind::Motion(k) => k.title(),
        Kind::Part(_) => "INSERT PART",
        Kind::PartSize(_) => "Change Part Size",
        Kind::Pulley(_) => "ui.pulley.title",
        Kind::Tspline(_) => "ui.tspline.title",
        Kind::TsplineEdit(_) => "ui.tspline.edit_title",
        Kind::Note(_) => "ui.note_title",
        Kind::ModelGdt(k) => k.title(),
        Kind::Generator(_) => "ui.generator.title",
        Kind::Text(_) => "EDIT TEXT",
        Kind::TextMove(_) => "MOVE/COPY TEXT",
        Kind::ScaleInk { .. } => "cmd.sketch.scale_ink",
        Kind::PartingDraft { .. } => "cmd.solid.parting_draft",
        Kind::EditInk(_) => "cmd.sketch.edit_ink",
        Kind::SketchModify(k) => k.title(),
        _ => k.simple_metadata().map_or("", |(_, title)| title),
    }
}

/// Whether a new feature of this dialog's kind can be applied and the dialog kept open for the
/// next one (#6940): several extrusions from one sketch, fillets or holes in a row. Press Pull
/// works on the face it was opened on, so it ends with OK.
fn repeatable(d: &Dialog) -> bool {
    match &d.kind {
        Kind::SketchModify(k) => crate::sketch_modify_ui::repeatable(k),
        Kind::Extrude { .. } => !press_pull_extrude(d),
        // Paste opens Move/Copy just to place the component it made.
        Kind::Move { .. } => !crate::dialogs_move::pasted(d),
        Kind::Revolve { .. } | Kind::Fillet { .. } | Kind::Hole { .. } | Kind::Weld(_) => true,
        // A new section: Apply keeps it and leaves the dialog open, its plane cleared, for the next one.
        Kind::Section { add, .. } => *add,
        _ => false,
    }
}

/// Starts an Extrude or Revolve on a sketch from its menu in the history tree, or from
/// `ui.start` with `sketch` (#6940): the sketch's profiles start picked, as they always have
/// from the menu, and the sketch stays shown while the dialog is open, even when an earlier
/// feature uses it and hides it, so its regions can be clicked. With Apply, one sketch gives
/// several features in a row.
pub(crate) fn start_from_sketch(app: &mut SolveApp, command: &str, sketch: u64) {
    let n = crate::open_meshing::session_world(&app.session).sketch(sketch).map_or(0, |s| s.profiles.len());
    let items: Vec<Value> = (0..n).map(|i| json!({"type": "profile", "sketch": sketch, "index": i})).collect();
    let _ = app.run("select.set", json!({ "items": items }));
    app.start(command);
    if let Some(d) = app.dialog.as_mut() {
        if n == 0
            && let Some(input) = d.inputs.first_mut()
        {
            // The sketch has no profile: drop the default pick from another sketch.
            input.items.clear();
            // And the axis that came with it.
            if matches!(d.kind, Kind::Revolve { .. })
                && let Some(axis) = d.inputs.get_mut(1)
            {
                axis.items.clear();
            }
            d.take_centreline_axis(&app.session, Some(sketch));
        }
        d.work_from_sketch(sketch);
    }
    sync_feature_edit(app);
}

/// Whether the dialog is an extrude opened by Press Pull (the Q shortcut), which says
/// PRESS PULL, not EXTRUDE (#11705).
fn press_pull_extrude(d: &Dialog) -> bool {
    d.press_pull && matches!(d.kind, Kind::Extrude { .. })
}

/// The dialog's title: an extrude opened by Press Pull (the Q shortcut) says PRESS PULL, not
/// EXTRUDE (#11705).
fn title_of(d: &Dialog) -> &'static str {
    if press_pull_extrude(d) { "PRESS PULL" } else { title(&d.kind) }
}

pub(crate) fn hint(inp: &SelInput) -> &'static str {
    let a = inp.accept;
    if a & PROFILES != 0 {
        "click profiles in the view"
    } else if a == AXIS_PICKS {
        "click an axis, a sketch line, a straight or circular edge, or a cylinder face"
    } else if a & EDGES != 0 {
        "click edges or faces"
    } else if a & PLANES != 0 && a & CURVES != 0 {
        // Split Body's tool (#1552).
        "click a plane, a face or a sketch curve"
    } else if a & PLANES != 0 {
        "click a plane or planar face"
    } else if a & AXES != 0 {
        "click an axis or sketch line"
    } else if a & selection::SKETCH_LINES != 0 {
        "click sketch lines"
    } else if a & CURVES != 0 {
        "click sketch curves"
    } else if a & (selection::POINTS | selection::SKETCH_POINTS) != 0 {
        "click sketch points"
    } else if inp.label == "Components" {
        "click components"
    } else if inp.label == "Faces/Body" {
        // Shell (#794): faces open the hollow; a body alone seals a closed void inside.
        "click faces to remove, or a body in the Browser for a closed hollow"
    } else if a == selection::FEATURES {
        "click steps in the History or the Browser"
    } else if a & BODIES != 0 && a & selection::FEATURES != 0 {
        "click bodies, or click features in History or the Browser to follow their bodies"
    } else if a & BODIES != 0 {
        "click bodies"
    } else {
        "click faces"
    }
}

thread_local! {
    /// Faces already traced to their feature, by (revision, body, face).
    static FACE_FEATURE: std::cell::RefCell<(u64, std::collections::HashMap<(String, usize), Option<u64>>)> = Default::default();
}

/// The feature that made a face: the latest feature before which the face's point lay on no
/// face of the model.
pub(crate) fn feature_of_face(s: &Session, body: &str, index: usize, p: Vec3) -> Option<u64> {
    let key = (body.to_string(), index);
    if let Some(hit) = FACE_FEATURE.with(|c| {
        let c = c.borrow();
        if c.0 == s.revision { c.1.get(&key).copied() } else { None }
    }) {
        return hit;
    }
    let on_model = |st: &solidcraft_engine::doc::ModelState| {
        st.bodies.iter().any(|b| {
            let m = b.mesh();
            let bb = m.bounds();
            let tol = 1e-4 * (1.0 + bb.diagonal());
            p.x >= bb.min.x - tol
                && p.y >= bb.min.y - tol
                && p.z >= bb.min.z - tol
                && p.x <= bb.max.x + tol
                && p.y <= bb.max.y + tol
                && p.z <= bb.max.z + tol
                && m.triangles.iter().filter_map(|t| m.tri(t)).any(|t| point_tri_dist(p, t) < tol)
        })
    };
    let found = s
        .doc
        .features
        .iter()
        .rev()
        .filter(|f| !matches!(f.kind, FeatureKind::Sketch { .. }) && s.model.result(f.id).is_some_and(|r| r.error.is_none()))
        .find(|f| !on_model(&s.model.state_before(f.id)))
        .map(|f| f.id);
    FACE_FEATURE.with(|c| {
        let mut c = c.borrow_mut();
        if c.0 != s.revision {
            *c = (s.revision, std::collections::HashMap::new());
        }
        c.1.insert(key, found);
    });
    found
}

/// Distance from a point to a triangle.
pub(crate) fn point_tri_dist(p: Vec3, [a, b, c]: [Vec3; 3]) -> f64 {
    let n = (b - a).cross(c - a);
    let nn = n.dot(n);
    if nn > 1e-24 {
        let q = p - n * ((p - a).dot(n) / nn);
        let inside = [(a, b), (b, c), (c, a)].iter().all(|(u, v)| (*v - *u).cross(q - *u).dot(n) >= 0.0);
        if inside {
            return (p - q).len();
        }
    }
    p.dist_to_segment(a, b).min(p.dist_to_segment(b, c)).min(p.dist_to_segment(c, a))
}

/// The pattern objects' label: features are picked in the timeline.
fn objects_label(accept: Accept) -> &'static str {
    match accept {
        selection::FEATURES => "Features",
        selection::OCCURRENCES => "Components",
        FACES => "Faces",
        _ => "Objects",
    }
}

/// What a pattern or Mirror says when a sketch is clicked for its objects (#10057). It names what
/// to pick, so it shows as a hint rather than an error ([`missing_pick`]).
const SKETCH_NOT_OBJECT: &str =
    "Pick bodies or features: a sketch is neither. Repeat its curves with the sketch's own Pattern or Mirror, or extrude it first.";

fn is_pattern(k: &Kind) -> bool {
    matches!(k, Kind::PatternRect { .. } | Kind::PatternCirc { .. } | Kind::PathPattern { .. } | Kind::Mirror)
}

/// The Object Type row of a pattern: bodies (picked in the view), features (picked in the
/// timeline, e.g. a hole), or, for a pattern (not a mirror), components (placed again).
fn object_type_row(d: &mut Dialog, host: &mut impl tool_body::ToolBody, s: &Session) {
    let mirror = matches!(d.kind, Kind::Mirror);
    // A body or feature pattern can be redefined into one of components (#22942). A mirror of
    // components creates placements directly, while Edit Feature must redefine a timeline feature.
    let components = d.editing.is_none() || (!mirror && !edits_components(d, s));
    let Some(inp) = d.inputs.first() else { return };
    let cur = match inp.accept {
        selection::FEATURES => 1,
        selection::OCCURRENCES => 2,
        FACES => 3,
        _ => 0,
    };
    // Faces are copied by Rectangular and Circular Pattern only.
    let faces = matches!(d.kind, Kind::PatternRect { .. } | Kind::PatternCirc { .. });
    let offered: Vec<(usize, &str)> = [(0, "Bodies", true), (1, "Features", true), (2, "Components", components), (3, "Faces", faces)]
        .into_iter()
        .filter_map(|(ty, label, offered)| offered.then_some((ty, label)))
        .collect();
    let choices: Vec<&str> = offered.iter().map(|(_, label)| *label).collect();
    let mut chosen = offered.iter().position(|(ty, _)| *ty == cur).unwrap_or(0);
    // What the kinds are, and that a sketch is neither (#10057).
    tool_body::render(
        host,
        [crate::tool_form::Field::choice("pat_obj", "Object Type", &mut chosen, &choices).with_help(tr!("ui.pattern_object_type_tip"))],
    );
    let ty = offered.get(chosen).map_or(cur, |(ty, _)| *ty);
    if ty != cur {
        d.set_pattern_object_type(s, ty);
    }
    if ty == 3 {
        host.show([crate::tool_form::Field::hint("pattern_faces_note", tr!("ui.pattern_faces_tip"))]);
    }
    if d.editing.is_none() && !mirror && ty == 0 {
        crate::pattern_components::offer_row(d, host, s);
    }
    // Placements that are not a component's first one are placed once, with no timeline feature.
    if components
        && !mirror
        && ty == 2
        && let Some(inp) = d.inputs.first()
        && !inp.items.is_empty()
        && !placements_are_first_of_their_components(s, &inp.items)
    {
        host.show([crate::tool_form::Field::hint("component_once_note", tr!("pattern.components_placed_once"))]);
    }
}

fn align_object_type_row(d: &mut Dialog, host: &mut impl tool_body::ToolBody) {
    let Kind::Align { components, .. } = &mut d.kind else { return };
    let Some(inp) = d.inputs.first_mut() else { return };
    let cur = usize::from(*components);
    let mut ty = cur;
    tool_body::render(host, [crate::tool_form::Field::choice("align_obj", "Object Type", &mut ty, &["Bodies", "Components"])]);
    if ty != cur {
        *components = ty == 1;
        inp.label = if *components { "Components" } else { "Bodies" };
        inp.accept = if *components { BODIES } else { selection::BODY_OR_FEATURE };
        inp.tip = Some(crate::dialogs_align::objects_tip(*components));
        let back = d.other_objects.get_mut(ty).map(std::mem::take).unwrap_or_default();
        let items = std::mem::replace(&mut inp.items, back);
        if let Some(slot) = d.other_objects.get_mut(cur) {
            *slot = items;
        }
        d.active = 1;
        d.error = None;
    }
}

/// Rows above the selection inputs: the pattern type and object type, the Hole placement (one
/// face point, or sketch points).
fn placement_row(d: &mut Dialog, host: &mut impl tool_body::ToolBody, app: &SolveApp) {
    let session = &app.session;
    if let Kind::Appearance(k) = &mut d.kind {
        crate::dialogs_appearance::apply_to_row(host, k, &mut d.inputs, &mut d.mode_drafts);
        return;
    }
    if matches!(d.kind, Kind::Mirror) {
        object_type_row(d, host, session);
        return;
    }
    // Align's Object Type is under its Options (`dialogs_dense::align_rows`).
    if matches!(d.kind, Kind::Align { .. }) {
        return;
    }
    if matches!(d.kind, Kind::Move { .. }) {
        crate::dialogs_move::object_row(app, d, host);
        return;
    }
    let current = match d.kind {
        Kind::PatternRect { .. } => Some(0),
        Kind::PatternCirc { .. } => Some(1),
        Kind::PathPattern { .. } => Some(2),
        _ => None,
    };
    if let Some(cur) = current {
        let mut ty = cur;
        tool_body::render(host, [crate::tool_form::Field::choice("pat_type", "Type", &mut ty, &["Rectangular", "Circular", "Path"])]);
        if ty != cur {
            switch_pattern_type(d, session, cur, ty);
        }
        object_type_row(d, host, session);
        return;
    }
    if crate::hole_folder::active(d) {
        crate::hole_folder::note(app, d, host);
        return;
    }
    let Kind::Hole { opts, .. } = &mut d.kind else { return };
    let mut m = usize::from(opts.multiple);
    tool_body::render(host, [crate::tool_form::Field::choice("hole_place", "Placement", &mut m, &["Single", "Multiple"])]);
    if (m == 1) != opts.multiple {
        set_hole_placement(d, m == 1);
    }
}

fn path_pattern_inputs() -> Vec<SelInput> {
    vec![SelInput::new("Objects", BODIES, true), SelInput::new("Path", CURVES | EDGES, true).chains()]
}

/// Keep the feature draft and selection references for each pattern method while sharing its objects.
fn switch_pattern_type(d: &mut Dialog, session: &Session, cur: usize, ty: usize) {
    // A path pattern copies no faces: it goes back to Bodies.
    if ty == 2 && d.pattern_uses_faces() {
        d.set_pattern_object_type(session, 0);
    }
    // Same objects, the new pattern's other inputs.
    let objects = d.inputs.first().cloned();
    let (kind, inputs) = match ty {
        0 => (
            Kind::PatternRect {
                count: "3".into(),
                spacing: length_default(session, "20"),
                count2: "1".into(),
                spacing2: length_default(session, "20"),
                extent: length_default(session, "100"),
                extent2: length_default(session, "100"),
                list: default_spacing_list(session),
                list2: default_spacing_list(session),
            },
            vec![
                SelInput::new("Objects", BODIES, true),
                SelInput::new("Direction", AXES | EDGES, false),
                SelInput::new("Direction 2", AXES | EDGES, false),
            ],
        ),
        1 => (
            Kind::PatternCirc { count: "6".into(), angle: "360 deg".into() },
            vec![SelInput::new("Objects", BODIES, true), SelInput::new("Axis", AXIS_PICKS, false)],
        ),
        _ => (
            Kind::PathPattern {
                count: "4".into(),
                spacing: length_default(session, "20"),
                start: String::new(),
                start_fraction: String::new(),
                fraction: false,
            },
            path_pattern_inputs(),
        ),
    };
    let mut next = d.pattern_drafts.remove(&ty).unwrap_or_else(|| PatternDraft { kind, inputs, extra: Map::new() });
    if let (Some(slot), Some(objects)) = (next.inputs.first_mut(), objects) {
        *slot = objects;
    }
    // The Quantity typed, and the pitch a rectangular and a path pattern share, stay as typed
    // when the pattern type changes (owner, 2026-12-17). A path pattern's `spacing` is its pitch
    // only at Spacing: at Distance (`distance` in its options) it is the first-to-last extent,
    // which is not a pitch, so it neither goes nor is overwritten.
    let (typed_count, typed_spacing) = match &d.kind {
        Kind::PatternRect { count, spacing, .. } => (Some(count.clone()), Some(spacing.clone())),
        Kind::PathPattern { count, spacing, .. } => (Some(count.clone()), (!d.extra.contains_key("distance")).then(|| spacing.clone())),
        Kind::PatternCirc { count, .. } => (Some(count.clone()), None),
        _ => (None, None),
    };
    let next_is_pitch = !next.extra.contains_key("distance");
    match &mut next.kind {
        Kind::PatternRect { count, spacing, .. } | Kind::PathPattern { count, spacing, .. } => {
            if let Some(typed) = typed_count {
                *count = typed;
            }
            if let Some(typed) = typed_spacing.filter(|_| next_is_pitch) {
                *spacing = typed;
            }
        }
        Kind::PatternCirc { count, .. } => {
            if let Some(typed) = typed_count {
                *count = typed;
            }
        }
        _ => {}
    }
    let last = PatternDraft {
        kind: std::mem::replace(&mut d.kind, next.kind),
        inputs: std::mem::replace(&mut d.inputs, next.inputs),
        extra: std::mem::replace(&mut d.extra, next.extra),
    };
    d.pattern_drafts.insert(cur, last);
    d.set_pattern_skipped(Vec::new(), Vec::new());
    d.pattern_skip_selecting = false;
    d.listed = None;
    d.list_hover = None;
    d.advance();
}

/// Switch a Hole dialog between Single (a face place) and Multiple (sketch points) placement:
/// Each method retains its placement picks and direction. Target Bodies are shared.
fn set_hole_placement(d: &mut Dialog, multiple: bool) {
    let Kind::Hole { opts, .. } = &mut d.kind else { return };
    if opts.multiple == multiple {
        return;
    }
    opts.multiple = multiple;
    let kept_targets = d.inputs.iter().find(|i| i.label == targets::TARGETS).map(|i| i.items.clone()).unwrap_or_default();
    let previous = d.other_hole_placement.take();
    let next = previous
        .unwrap_or_else(|| HolePlacementDraft { inputs: if multiple { multiple_hole_inputs() } else { single_hole_inputs() }, direction: None });
    let old = HolePlacementDraft { inputs: std::mem::replace(&mut d.inputs, next.inputs), direction: d.extra.remove("direction") };
    d.other_hole_placement = Some(old);
    if let Some(direction) = next.direction {
        d.extra.insert("direction".into(), direction);
    }
    if let Some(targets) = d.inputs.iter_mut().find(|i| i.label == targets::TARGETS) {
        targets.items = kept_targets;
    }
    if !multiple
        && d.editing.is_some()
        && let Some(face) = d.inputs.first_mut()
    {
        face.multi = false;
    }
    d.active = 0;
    d.listed = None;
    d.list_hover = None;
}

/// The sketch points a new Single Hole opens on, as a Multiple placement's Points input takes them
/// (`sketch:id`): every selected sketch point, when the selection holds no face (a face keeps
/// Single placement on it). Empty for any other dialog.
fn hole_preselected_points(s: &Session, d: &Dialog, selection: &[Sel]) -> Vec<Sel> {
    if !single_hole_takes_free_points(d) || d.editing.is_some() || selection.iter().any(|x| matches!(x, Sel::Face { .. })) {
        return Vec::new();
    }
    selection
        .iter()
        .filter(|x| !is_wire_point(s, x))
        .filter_map(|x| match x {
            Sel::SketchPoint { id } if id.contains(':') => Some(x.clone()),
            Sel::ExternalSketchPoint { sketch, id } => Some(Sel::SketchPoint { id: format!("{sketch}:{id}") }),
            _ => None,
        })
        .collect()
}

/// Does a click on a sketch point with no face under the cursor start Multiple placement with
/// that point (#3634)? Only while a Single hole has no place yet: Single places on faces, and
/// such a point would otherwise be ignored without a word.
fn single_hole_takes_free_points(d: &Dialog) -> bool {
    d.active == 0
        && matches!(&d.kind, Kind::Hole { opts, .. } if !opts.multiple)
        && !crate::hole_folder::active(d)
        && d.inputs.first().is_some_and(|i| i.items.is_empty())
}

/// The placement a click on a placed component's world body picks (`None` for root-component
/// bodies): the one directly under the active component, as the browser shows it. With the design
/// active a part inside a subassembly picks the subassembly; with the subassembly (or the part)
/// active it picks the part. A body outside the active component picks its top-level placement.
pub(crate) fn occurrence_path_of_body(s: &Session, body: &str) -> Option<Vec<u64>> {
    let path = body_placement_path(s, body)?;
    let depth = pick_depth(s, &path);
    let path: Vec<u64> = path.into_iter().take(depth).collect();
    (!path.is_empty()).then_some(path)
}

/// The full placement path of the component a body is in, to its innermost component: `None`
/// for a body at the design's root. A component pick keeps only part of it
/// ([`occurrence_path_of_body`]).
pub(crate) fn body_placement_path(s: &Session, body: &str) -> Option<Vec<u64>> {
    let st = crate::open_meshing::session_world(s);
    let b = st.body(body)?;
    if s.doc.model_body_component(b) == 0 {
        return None;
    }
    let model = s.model.state();
    let (_, _, _, path, _) = s.placed_document().body_frames_with_source(&model).into_iter().find(|(world, ..)| world == body)?;
    (!path.is_empty()).then_some(path)
}

/// [`occurrence_path_of_body`] for many bodies of one frame: the placed bodies are listed once, on
/// the first body of a component, not once per body. Nothing outlives the value, so it never
/// goes stale.
pub(crate) struct PlacementPaths<'a> {
    s: &'a Session,
    world: std::sync::Arc<solidcraft_engine::doc::ModelState>,
    /// World body name to its first row's full placement path (as `find` takes the first row).
    rows: Option<std::collections::HashMap<String, Vec<u64>>>,
}

#[cfg(test)]
thread_local! {
    /// How many tables [`PlacementPaths`] built on this thread.
    pub(crate) static PLACEMENT_TABLES_BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl<'a> PlacementPaths<'a> {
    pub(crate) fn new(s: &'a Session) -> Self {
        Self { s, world: crate::open_meshing::session_world(s), rows: None }
    }

    /// Same answer as [`body_placement_path`].
    pub(crate) fn full_path(&mut self, body: &str) -> Option<Vec<u64>> {
        let b = self.world.body(body)?;
        if self.s.doc.model_body_component(b) == 0 {
            return None;
        }
        let s = self.s;
        let rows = self.rows.get_or_insert_with(|| {
            #[cfg(test)]
            PLACEMENT_TABLES_BUILT.with(|n| n.set(n.get() + 1));
            let mut rows = std::collections::HashMap::new();
            for (world, _, _, path, _) in s.placed_document().body_frames_with_source(&s.model.state()) {
                rows.entry(world).or_insert(path);
            }
            rows
        });
        rows.get(body).filter(|path| !path.is_empty()).cloned()
    }

    /// Same answer as [`occurrence_path_of_body`].
    pub(crate) fn occurrence_path_of_body(&mut self, body: &str) -> Option<Vec<u64>> {
        let path = self.full_path(body)?;
        let depth = pick_depth(self.s, &path);
        let path: Vec<u64> = path.into_iter().take(depth).collect();
        (!path.is_empty()).then_some(path)
    }
}

/// How many ids of a body's full placement `path` a component pick keeps (see
/// [`occurrence_path_of_body`]).
pub(crate) fn pick_depth(s: &Session, path: &[u64]) -> usize {
    let context = match &s.active_occurrence_path {
        Some(active) => Some(active.len()),
        // An active component without an exact placement: the placement of it on this path.
        None if s.active_component != 0 => {
            path.iter().position(|id| s.doc.occurrences.iter().any(|o| o.id == *id && o.component == s.active_component)).map(|i| i + 1)
        }
        None => Some(0),
    };
    match context {
        Some(n) if s.active_occurrence_path.as_deref().is_none_or(|active| path.starts_with(active)) => (n + 1).min(path.len()),
        _ => 1,
    }
}

/// The note Align shows when a picked component sits inside a subassembly placed more than once.
const ALIGN_SHARED_WARNING: &str = "This component is inside a subassembly placed more than once: aligning it moves it in every placement.";

/// Does aligning these Components picks move a placement shared by several subassembly copies?
pub(crate) fn align_moves_shared(s: &Session, items: &[Sel]) -> bool {
    occurrence_paths(s, items).iter().any(|path| s.occurrence_shared(path))
}

/// The components Align moves: those picked, or with none picked the one holding the From pick
/// (in Assemble mode the placement a drag on it moves, else the one just inside the active
/// component). The To pick must be on something the move does not carry.
pub(crate) fn align_components(app: &SolveApp, d: &Dialog) -> Result<Vec<Vec<u64>>, String> {
    let s = &app.session;
    let body_of = |i: usize| match sels(d, i).first() {
        Some(Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. }) if !body.is_empty() => Some(body.clone()),
        _ => None,
    };
    let mut paths = occurrence_paths(s, sels(d, 0));
    if paths.is_empty() {
        let body = body_of(1).ok_or("select components first")?;
        // In Assemble mode the placement a drag on it moves, under the Drag choice: on
        // Subassembly or Local joint a part inside a free subassembly, not the subassembly.
        let path = if s.assembling() {
            crate::occurrence_drag::scoped_placement_of(app, &body).ok().map(|(path, _)| path)
        } else {
            crate::occurrence_drag::placement_of(app, &body)
        };
        paths.push(path.ok_or_else(|| tr!("ui.align_faces_not_a_part").to_string())?);
    }
    if let Some(target) = body_of(2)
        && paths.iter().any(|path| crate::occurrence_drag::moving_bodies(app, path, &[]).binary_search(&target).is_ok())
    {
        return Err(tr!("ui.align_faces_same_part").to_string());
    }
    Ok(paths)
}

pub(crate) fn occurrence_paths(s: &Session, items: &[Sel]) -> Vec<Vec<u64>> {
    let mut out = Vec::new();
    for item in items {
        let path = match item {
            Sel::Occurrence { path } if !path.is_empty() => Some(path.clone()),
            Sel::Body { name } => occurrence_path_of_body(s, name),
            _ => None,
        };
        if let Some(p) = path
            && !out.contains(&p)
        {
            out.push(p);
        }
    }
    out
}

/// Distinguish a component's reference geometry without exposing its internal placement key.
/// The pattern is a message (`dialog.component_origin`), so the label reads in the interface's
/// language; the item goes by the name the preferences give the origin planes.
pub(crate) fn component_origin_label(s: &Session, names: crate::prefs::OriginPlaneNames, name: &str) -> Option<String> {
    // A construction feature answers to its own name first, as the resolvers do: a feature
    // named like a datum key resolves to the feature, so its chip says the feature's name
    // (`selection_label` falls back to it), not a placement's (#7313 review).
    if s.doc.find_feature(name).is_some() {
        return None;
    }
    let (path, item) = solidcraft_engine::origins::item(name)?;
    let placement =
        path.iter().filter_map(|id| s.doc.occurrences.iter().find(|o| o.id == *id).map(|o| o.name.as_str())).collect::<Vec<_>>().join(" / ");
    Some(tr!("dialog.component_origin", placement = &placement, item = names.label(item)))
}

/// A picked item as its chip shows it. A round edge or face says what it stands for in `inp`:
/// its axis in an axis input, a circle's centre in a point input. An origin plane goes by
/// the name the preferences give it.
pub(crate) fn selection_label(s: &Session, names: crate::prefs::OriginPlaneNames, d: &Dialog, inp: &SelInput, item: &Sel) -> String {
    if let Sel::Plane { name, .. } | Sel::Axis { name, .. } | Sel::ConstructionPoint { name, .. } = item
        && let Some(label) = component_origin_label(s, names, name)
    {
        return label;
    }
    let axis = inp.accept == selection::AXIS_PICKS && round_axis(s, item).is_some();
    let sketch_name = |id| s.doc.feature(id).map(|f| f.name.clone()).unwrap_or_else(|| tr!("browser.sketch_name", number = &id.to_string()));
    // Another sketch's point (a Sphere's centre, #9403), named as Select Other names it.
    let external_point = |sketch: u64, id: &str| {
        let state = crate::open_meshing::session_world(s);
        let point = state.sketch(sketch).map_or_else(|| id.to_string(), |ss| crate::select_other::point_label(&ss.sketch, id));
        tr!("dialog.selection_external_point", point = &point, sketch = &sketch_name(sketch))
    };
    match item {
        Sel::SketchCurve { id, .. } => id.clone(),
        Sel::SketchPoint { id } => match crate::sketch_modify_ui::point_id(s, item) {
            Some(point) => point.to_string(),
            // A point of a sketch that isn't being edited, such as a Hole's points (#17445): its
            // sketch's name and the point, not the internal `sketch:point` id.
            None => match id.split_once(':').and_then(|(sketch, point)| Some((sketch.parse::<u64>().ok()?, point))) {
                Some((sketch, point)) => external_point(sketch, point),
                None => id.clone(),
            },
        },
        Sel::SketchMidpoint { id } => tr!("dialog.selection_midpoint", id = id),
        Sel::ExternalSketchCurve { sketch, id } => {
            tr!("dialog.selection_external_curve", sketch = &sketch_name(*sketch), id = id)
        }
        Sel::ExternalSketchPoint { sketch, id } | Sel::PlacedSketchPoint { sketch, id, .. } => external_point(*sketch, id),
        Sel::SketchConstraint { id } => tr!("dialog.selection_constraint", id = id),
        Sel::Profile { sketch, index } => {
            tr!("dialog.selection_profile", sketch = &sketch_name(*sketch), number = &index.saturating_add(1).to_string())
        }
        Sel::Plane { name, .. } => names.label(name).to_string(),
        Sel::Axis { name, .. } | Sel::ConstructionPoint { name, .. } | Sel::Body { name } | Sel::JointOrigin { name } => name.clone(),
        Sel::Face { body, index, .. } if axis => format!("{body} · face {index} axis"),
        // Points picked on one face are told apart by where they are (#24384).
        Sel::Face { body, index, point } if inp.places => format!("{body} · face {index} · {}", crate::snap_wake::label(*point)),
        Sel::Face { body, index, .. } => format!("{body} · face {index}"),
        Sel::Edge { body, .. } if axis => format!("{body} · circle axis"),
        Sel::Edge { body, index, .. } if d.edge_is_centre(inp) && edge_circle(s, body, *index).is_some() => {
            format!("{body} · circle centre")
        }
        Sel::Edge { body, index, .. } => format!("{body} · edge {index}"),
        // A point of the model: a vertex, a snapped centre or middle, or the centre a round edge
        // stands for. Where it is tells two picks on one body apart.
        Sel::Vertex { body, point } if !body.is_empty() => format!("{body} · {}", crate::snap_wake::label(*point)),
        Sel::PointCloudPoint { cloud, point, .. } => {
            let name = s.doc.point_clouds.iter().find(|c| c.id == *cloud).map(|c| c.name.as_str()).unwrap_or("Point Cloud");
            format!("{name} · {}", crate::snap_wake::label(*point))
        }
        Sel::Feature { id } => {
            if inp.accept & BODIES != 0 && inp.accept & selection::FEATURES != 0 {
                let (name, detail, _) = feature_body_row(s, d, *id);
                format!("{name} · {detail}")
            } else {
                s.doc.feature(*id).map(|f| f.name.clone()).unwrap_or_else(|| format!("Feature {id}"))
            }
        }
        Sel::Drawing { object, .. } => format!("Drawing object {object}"),
        Sel::Occurrence { path } if path.is_empty() => s.doc.name.clone(),
        Sel::Occurrence { path } => s.occurrence_placement(path).map(|p| p.name).unwrap_or_else(|_| "Component".into()),
        Sel::Vertex { point, .. } => {
            let state = crate::open_meshing::session_world(s);
            match s.active_sketch.and_then(|id| state.sketch(id)) {
                // A point on the sketch's plane: where it is in the sketch.
                Some(sk) if (sk.plane.to_world(sk.plane.to_local(*point)) - *point).len() < 1e-6 => {
                    let p = sk.plane.to_local(*point);
                    format!("({:.2}, {:.2}) mm", p.x, p.y)
                }
                // A snap point (a centre, a middle) off the sketch's plane or outside a sketch:
                // where it is in the model.
                _ => crate::snap_wake::label(*point),
            }
        }
    }
}

/// Whether a pick into input `index` replaces the saved reference kept for it. A multi list keeps
/// the reference of each row still picked (`saved_rows`), except Trim's tool list, whose kept
/// fixed plane goes once another tool is picked, so clearing that tool cannot bring the old plane
/// back.
fn pick_replaces_stored_reference(d: &Dialog, index: usize) -> bool {
    !d.inputs.get(index).is_some_and(|i| i.multi) || (index == 1 && matches!(d.kind, Kind::Surface(crate::dialogs_surface::Surf::Trim { .. })))
}

/// Saved planes/vectors/axes are real inputs even when they have no selection chip.
fn stored_input_reference_key(d: &Dialog, index: usize) -> Option<&'static str> {
    if matches!(d.kind, Kind::Surface(crate::dialogs_surface::Surf::SplitFace { .. })) {
        return match index {
            0 => Some(crate::dialogs_surface::SPLIT_MISSING_TARGET),
            1 => Some("plane"),
            _ => None,
        };
    }
    if matches!(d.kind, Kind::Primitive { cmd: "solid.coil", .. }) && index == 1 {
        return Some("axis");
    }
    if matches!(d.kind, Kind::Split { trim: false, .. }) && index == 1 {
        return Some("split_tool_mode");
    }
    if matches!(d.kind, Kind::OffsetPlane { .. }) {
        return match index {
            0 => Some("base"),
            1 => Some("through"),
            _ => None,
        };
    }
    if matches!(d.kind, Kind::TangentPlane { .. }) && index == 2 {
        return Some("point");
    }
    // An edited Plane at Angle's saved fixed plane goes once another Plane is picked (#29494).
    if matches!(d.kind, Kind::AnglePlane { .. }) && index == 0 {
        return Some("base");
    }
    if let Kind::Construct {
        command:
            "construct.plane.axis_point"
            | "construct.plane.two_edges"
            | "construct.plane.three_points"
            | "construct.plane.perpendicular"
            | "construct.plane.square_to_line"
            | "construct.point.vertex"
            | "construct.point.two_edges"
            | "construct.point.three_planes"
            | "construct.point.center"
            | "construct.point.edge_plane"
            | "construct.point.along_path"
            | "construct.point.average"
            | "construct.axis.through_cylinder"
            | "construct.axis.normal_to_face"
            | "construct.axis.two_planes"
            | "construct.axis.two_points"
            | "construct.axis.edge",
        keys,
        ..
    } = &d.kind
    {
        return keys.get(index).copied();
    }
    if matches!(d.kind, Kind::Mirror) && index == 1 {
        return Some("plane");
    }
    if matches!(d.kind, Kind::PartingDraft { .. }) && index == 0 {
        return Some("plane");
    }
    // A fixed plane Edit Feature kept, until another pick takes its place.
    if index == 1 {
        match &d.kind {
            Kind::Draft { .. } => return Some("neutral"),
            Kind::ReplaceFace => return Some("target"),
            Kind::Surface(crate::dialogs_surface::Surf::SplitFace { .. } | crate::dialogs_surface::Surf::Trim { .. }) => return Some("plane"),
            Kind::Surface(crate::dialogs_surface::Surf::Extend { .. }) if d.extra.get("up_to").is_some_and(|v| v.get("origin").is_some()) => {
                return Some("up_to");
            }
            _ => {}
        }
    }
    if matches!(d.kind, Kind::Section { .. }) && index == 0 {
        return Some("plane");
    }
    if matches!(d.kind, Kind::PatternRect { .. }) {
        return match index {
            1 => Some("dir1"),
            2 => Some("dir2"),
            _ => (0..2).find(|&direction| d.pattern_reference_input(direction) == Some(index)).map(|direction| PATTERN_REFERENCES[direction]),
        };
    }
    if !d.inputs.first().is_some_and(|i| i.accept == selection::FEATURES) {
        return None;
    }
    match (&d.kind, index) {
        (Kind::PatternCirc { .. }, 1) => Some("axis"),
        _ => None,
    }
}

/// A saved Coil sketch line that could not refill its pick. Keep it in the command parameters
/// until the user supplies a replacement, while presenting empty controls for the axis.
fn unresolved_coil_axis(d: &Dialog, s: &Session) -> bool {
    if !matches!(d.kind, Kind::Primitive { cmd: "solid.coil", .. }) || d.inputs.get(1).is_none_or(|input| !input.items.is_empty()) {
        return false;
    }
    let Some(FeatureKind::Coil { axis_ref: Some(AxisRef::SketchLine { curve, sketch }), .. }) =
        d.editing.and_then(|(id, _)| s.doc.feature(id)).map(|f| &f.kind)
    else {
        return false;
    };
    let owner = sketch.map(Value::from);
    d.extra.get("axis").is_some_and(|axis| axis.get("curve").and_then(Value::as_str) == Some(curve.as_str()) && axis.get("sketch") == owner.as_ref())
}

/// An explicit axis as its dialog holds it, in the world: the origin evaluated with the
/// parameters (an untouched axis is restored as saved, expressions included:
/// `solidcraft_engine::frames::to_local`). An origin that cannot be evaluated is kept as saved.
pub(crate) fn line_axis_value(s: &Session, frame: &solidcraft_engine::doc::Mat, origin: &solidcraft_engine::doc::PointExpr, dir: Vec3) -> Value {
    let dir_world = pt(solidcraft_engine::doc::apply_vector(frame, dir));
    match s.doc.eval_point(origin) {
        Ok(at) => json!({"origin": pt(solidcraft_engine::doc::apply_point(frame, at)), "dir": dir_world}),
        Err(_) => json!({"origin": origin, "dir": dir_world}),
    }
}

/// A Coil's saved axis line in world coordinates, its origin still written as the expressions it
/// was given so that editing another field leaves it following its parameters.
fn coil_line_axis_value(frame: &solidcraft_engine::doc::Mat, origin: &solidcraft_engine::doc::PointExpr, dir: Vec3) -> Value {
    let mut origin = origin.clone();
    if !solidcraft_engine::doc::is_identity(frame) {
        solidcraft_engine::doc::map_point_expr(frame, &mut origin);
    }
    json!({"origin": origin, "dir": pt(solidcraft_engine::doc::apply_vector(frame, dir))})
}

fn stored_revolve_axis(kind: &Kind) -> Option<&Value> {
    match kind {
        Kind::Revolve { axis, .. } | Kind::Surface(crate::dialogs_surface::Surf::Revolve { axis, .. }) => axis.as_ref(),
        _ => None,
    }
}

/// Give the keyboard back from whatever text editor holds it, so the pick field clicked into
/// becomes the one field that looks active (#10066).
fn surrender_keyboard_focus(ui: &egui::Ui) {
    if let Some(id) = ui.ctx().memory(|memory| memory.focused()) {
        ui.ctx().memory_mut(|memory| memory.surrender_focus(id));
    }
}

/// What a pick row says: whether it holds picks, its prompt and its tooltip.
struct PickText {
    filled: bool,
    prompt: String,
    help: String,
    clearable: bool,
}

/// The words of input `i`'s pick row.
fn pick_text(
    d: &Dialog,
    s: &Session,
    names: crate::prefs::OriginPlaneNames,
    i: usize,
    inp: &SelInput,
    shell_count: Option<usize>,
    unresolved_axis: bool,
) -> PickText {
    let alignment = crate::dialogs_assembly::stored_alignment(&d.kind, i);
    let stored_reference = stored_input_reference_key(d, i)
        .and_then(|key| d.extra.get(key))
        .or(alignment.as_ref())
        .filter(|_| inp.items.is_empty() && !(i == 1 && unresolved_axis));
    // A chip: "↖ Select" (outlined) while empty, "N selected" (filled) once picked.
    let custom_axis = i == 1 && inp.items.is_empty() && stored_revolve_axis(&d.kind).is_some();
    // Frame's Path counts its rows: a lone first point of a pair is none yet.
    let frame_rows = (i == 0 && matches!(d.kind, Kind::Frame(_))).then(|| crate::dialogs_frame::path_count(&inp.items));
    let filled = frame_rows.map_or(!inp.items.is_empty(), |n| n > 0) || custom_axis || stored_reference.is_some();
    let text = if filled {
        if let Some(face) = alignment.as_ref().and_then(|v| v.get("face")).and_then(Value::as_str).filter(|_| inp.items.is_empty()) {
            face.to_string()
        } else if let Some(reference) = alignment.as_ref().and_then(|v| v.get("reference")).filter(|_| inp.items.is_empty()) {
            reference
                .get("name")
                .or_else(|| reference.get("axis"))
                .or_else(|| reference.get("plane"))
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| {
                    let name = reference
                        .get("feature")
                        .or_else(|| reference.get("sketch"))
                        .and_then(Value::as_u64)
                        .and_then(|id| s.doc.feature(id))
                        .map(|feature| feature.name.clone())
                        .unwrap_or_else(|| tr!("dialog.missing_alignment_reference").into());
                    reference.get("curve").and_then(Value::as_str).map_or_else(|| name.clone(), |curve| format!("{name} / {curve}"))
                })
        } else if stored_reference.is_some() && matches!(d.kind, Kind::Section { .. }) {
            tr!("ui.viewport_status_section_plane").into()
        } else if stored_reference.is_some()
            && (matches!(d.kind, Kind::OffsetPlane { .. } | Kind::PartingDraft { .. })
                || (matches!(d.kind, Kind::AnglePlane { .. }) && i == 0)
                || stored_reference.is_some_and(|v| v.get("origin").is_some() && v.get("x_dir").is_some())
                    && matches!(d.kind, Kind::Draft { .. } | Kind::ReplaceFace | Kind::Surface(_)))
        {
            tr!("sketch_panel.plane_fixed").into()
        } else if stored_reference.is_some() && PATTERN_REFERENCE_LABELS.contains(&inp.label) {
            inp.items.first().map(|item| selection_label(s, names, d, inp, item)).unwrap_or_else(|| tr!("ui.pattern_saved_reference").into())
        } else if custom_axis || stored_reference.is_some() {
            tr!("dialog.custom_axis").into()
        } else if !inp.multi {
            inp.items.first().map(|item| selection_label(s, names, d, inp, item)).unwrap_or_default()
        } else {
            let count = if i == 0 { shell_count.or(frame_rows).unwrap_or(inp.items.len()) } else { inp.items.len() };
            tr!("dialog.selected_count", count = &count.to_string())
        }
    } else {
        tr!("dialog.select").to_owned()
    };
    let selected_text = text.strip_prefix("↖ ").unwrap_or(&text);
    let prompt = if filled { selected_text } else { empty_field_prompt(d, inp).unwrap_or(selected_text) };
    let input_hint =
        || inp.tip.map_or_else(|| format!("{} (click to pick into this input)", hint(inp)), |id| solidcraft_ui_text::tr_by_id(id).to_string());
    let help = if let Some(reference) = stored_reference {
        if alignment.is_some() && !selected_text.is_empty() {
            format!("{selected_text}\n{}", input_hint())
        } else if matches!(d.kind, Kind::Primitive { cmd: "solid.coil", .. }) && reference.is_object() {
            // A Coil's saved line or lost model edge, in the words Revolve uses (#29824).
            custom_axis_help(s, reference)
        } else {
            reference.to_string()
        }
    } else if custom_axis {
        stored_revolve_axis(&d.kind).map_or_else(|| hint(inp).to_string(), |axis| custom_axis_help(s, axis))
    } else if !inp.multi && !inp.items.is_empty() && !selected_text.is_empty() {
        format!("{selected_text}\n{}", input_hint())
    } else {
        input_hint()
    };
    // An edited Fillet's or Chamfer's saved edges that no longer exist can be cleared too.
    let missing = i == 0 && matches!(d.kind, Kind::Fillet { .. }) && !d.missing_edges.is_empty();
    PickText { filled, prompt: prompt.to_owned(), help, clearable: !inp.items.is_empty() || stored_reference.is_some() || missing }
}

/// The tooltip of an Axis row that holds a saved axis no pick stands for: a line by its origin and
/// direction, or a kept edge or face of the model (one no longer found) by where it was.
fn custom_axis_help(s: &Session, axis: &Value) -> String {
    let coordinates = |v: Option<&Value>, length: bool| -> String {
        let shown = |c: &Value| match (c.as_f64(), c.as_str()) {
            (Some(n), _) if length => crate::length_input::shown(&s.doc, n),
            (Some(n), _) => {
                let text = format!("{n:.6}");
                let text = text.trim_end_matches('0').trim_end_matches('.');
                if text == "-0" { "0".to_owned() } else { text.to_owned() }
            }
            // A coordinate saved as an expression, shown as its value when it has one.
            (None, Some(expr)) => s.doc.eval(expr, ValueKind::Length).map_or_else(|_| expr.to_owned(), |mm| crate::length_input::shown(&s.doc, mm)),
            (None, None) => c.to_string(),
        };
        let text = v
            .and_then(Value::as_array)
            .map_or_else(|| v.map(ToString::to_string).unwrap_or_default(), |c| c.iter().map(shown).collect::<Vec<_>>().join(", "));
        format!("({text})")
    };
    if let Some(at) = axis.get("at") {
        tr!("dialog.custom_axis_help_at", point = &coordinates(Some(at), true))
    } else if axis.get("origin").is_some() || axis.get("dir").is_some() {
        tr!("dialog.custom_axis_help_line", origin = &coordinates(axis.get("origin"), true), direction = &coordinates(axis.get("dir"), false))
    } else {
        tr!("dialog.custom_axis_help").into()
    }
}

/// An input named by where it was when its row was drawn and by its label: a control may add or
/// take away inputs between drawing a row and doing what the row asked.
type PickAt = (usize, &'static str);

/// What the pick rows drawn asked for, done afterwards ([`apply_pick_events`]).
#[derive(Default)]
struct PickEvents {
    drawn: Vec<PickAt>,
    invert: bool,
    clear: Option<PickAt>,
    activate: Option<PickAt>,
    toggle_list: Option<PickAt>,
    hovered: Option<(PickAt, Sel)>,
    remove: Option<(PickAt, usize, Sel)>,
    /// A row of an edited Fillet's saved edges that no longer exist ([`Dialog::remove_missing_edge`]).
    remove_missing: Option<usize>,
    chain_set: Option<(PickAt, bool)>,
    /// A Path row's own turn set (`dialogs_frame::set_row_turn`): its item and the turn in degrees.
    turn: Option<(PickAt, Sel, f64)>,
}

impl PickEvents {
    /// Note what one row's outcome asked for; `item_at` gives a listed row's item, after the
    /// `gone` rows of missing saved edges that come first. True when the row took the keyboard back.
    fn note(
        &mut self,
        at: PickAt,
        outcome: &solidcraft_ui_intent::form::PickOutcome,
        single: Option<&Sel>,
        gone: usize,
        item_at: impl Fn(usize) -> Option<Sel>,
    ) -> bool {
        self.drawn.push(at);
        if outcome.chip_hovered
            && let Some(item) = single
        {
            self.hovered = Some((at, item.clone()));
        }
        if outcome.activate {
            self.activate = Some(at);
        }
        if outcome.clear {
            self.clear = Some(at);
        }
        if outcome.toggle {
            self.toggle_list = Some(at);
        }
        if let Some(on) = outcome.chain {
            self.chain_set = Some((at, on));
        }
        if let Some(item) = outcome.hovered.and_then(&item_at) {
            self.hovered = Some((at, item));
        }
        if let Some((row, degrees)) = outcome.turned
            && let Some(item) = row.checked_sub(gone).and_then(|_| item_at(row))
        {
            self.turn = Some((at, item, degrees));
        }
        match outcome.removed {
            Some(row) if row < gone => self.remove_missing = Some(row),
            Some(row) => {
                if let Some(item) = item_at(row) {
                    self.remove = Some((at, row - gone, item));
                }
            }
            None => {}
        }
        outcome.activate || outcome.clear
    }
}

/// Where the input a row was drawn for is now.
fn pick_index(d: &Dialog, (index, label): PickAt) -> Option<usize> {
    if d.inputs.get(index).is_some_and(|inp| inp.label == label) { Some(index) } else { d.inputs.iter().position(|inp| inp.label == label) }
}

/// Do what the pick rows drawn asked for. True when the view needs drawing again.
fn apply_pick_events(d: &mut Dialog, s: &Session, events: PickEvents) -> bool {
    let drawn: Vec<usize> = events.drawn.iter().filter_map(|at| pick_index(d, *at)).collect();
    let hovered = events.hovered.and_then(|(at, item)| Some((pick_index(d, at)?, item)));
    // The row under the pointer lights its item in the view; rows of inputs drawn elsewhere
    // keep theirs.
    let ours = |h: &Option<(usize, Sel)>| {
        h.as_ref().is_some_and(|(i, _)| {
            drawn.contains(i)
                && !crate::boundary_curves::lists_curves(&d.boundary_groups, s, &d.kind, &d.inputs, *i)
                && !crate::dialogs_surface::split_tool_cards(s, &d.kind, &d.inputs, *i)
        })
    };
    let mut repaint = false;
    if hovered.is_some() || ours(&d.list_hover) {
        repaint = d.list_hover != hovered;
        d.list_hover = hovered;
    }
    if let Some(i) = events.toggle_list.and_then(|at| pick_index(d, at))
        && !crate::dialogs_frame::toggle_own_rows(&mut d.kind, i)
    {
        d.listed = if d.listed == Some(i) { None } else { Some(i) };
    }
    if let Some((input, row, item)) = events.remove
        && let Some(input) = pick_index(d, input)
    {
        d.remove_listed(s, input, row, &item);
    }
    if let Some(row) = events.remove_missing {
        d.remove_missing_edge(row);
    }
    if let Some((input, item, degrees)) = events.turn
        && let Some(input) = pick_index(d, input)
    {
        crate::dialogs_frame::set_row_turn(&mut d.kind, input, &item, degrees);
        repaint = true;
    }
    if let Some((input, on)) = events.chain_set
        && let Some(input) = pick_index(d, input)
    {
        d.set_input_chain(s, input, on);
    }
    if let Some(i) = events.activate.and_then(|at| pick_index(d, at)) {
        d.active = i;
        d.pattern_skip_selecting = false;
        // A click into the Profiles box is a choice to add profiles by pick (Extrude's automatic To Object).
        if let Kind::Extrude { smart, .. } = &mut d.kind {
            smart.profiles_chosen = i == 0;
        }
        d.awaiting_pick = true;
        d.pick_refused = None;
    }
    if events.invert {
        invert_extrude_profiles(d, s);
    }
    if let Some(i) = events.clear.and_then(|at| pick_index(d, at)) {
        clear_input(d, i);
        d.pattern_skip_selecting = false;
    }
    d.sync_thread(s);
    repaint
}

/// Only one field may look active at a time (#10066): while any control in this dialog (or a
/// text editor, including a canvas value box) holds the keyboard, no pick field draws its accent
/// ring, and clicking a pick field takes the keyboard back.
pub(crate) fn keyboard_elsewhere(ui: &egui::Ui) -> bool {
    crate::ui_kit::editor_has_focus(ui.ctx())
        || ui.ctx().memory(|m| m.focused()).is_some_and(|id| ui.ctx().read_response(id).is_some_and(|r| r.layer_id == ui.layer_id()))
}

/// The pick rows of the inputs in `range`: label, "N selected" (or a hint) and a clear button;
/// clicking a row makes it the active input. A pick box a control shows is left out: that
/// field that reveals it gets it right under itself ([`PickSlots`]).
pub(crate) fn input_rows_range(d: &mut Dialog, ui: &mut egui::Ui, s: &Session, names: crate::prefs::OriginPlaneNames, range: std::ops::Range<usize>) {
    // Edit Text shows its Path input among its own rows.
    if matches!(d.kind, Kind::Text(_)) {
        return;
    }
    let mut events = PickEvents::default();
    let keyboard_focus = keyboard_elsewhere(ui);
    let shell = range.contains(&0).then(|| d.shell_faces(s)).flatten();
    let shell_count = shell.as_ref().map(|faces| faces.len());
    let unresolved_axis = unresolved_coil_axis(d, s);
    let mut surrender = false;
    for (i, inp) in d.inputs.iter().enumerate().skip(range.start).take(range.end.saturating_sub(range.start)) {
        if inp.follows_control {
            continue;
        }
        // Keep the full control column for the profile picker. A narrow chip
        // places its centre under the clear/list actions. Draw Invert just
        // before the picker so Tab from Profiles still reaches Name directly.
        if i == 0 && invert_profile_sketch(d, s).is_some() {
            crate::tool_form::render(
                ui,
                [crate::tool_form::Field::action("invert_profiles", tr!("dialog.invert_profiles"), true, &mut events.invert)
                    .target("dialog:invert_profiles")],
            );
            surrender |= events.invert;
        }
        let active = i == d.active && !keyboard_focus && !d.pattern_skip_active();
        let text = pick_text(d, s, names, i, inp, shell_count, unresolved_axis);
        let enabled = crate::dialogs_assembly::alignment_input_available(d, i);
        // An edited Fillet's or Chamfer's saved edges that no longer exist: the first rows, in red.
        let missing: &[Vec3] = if i == 0 && matches!(d.kind, Kind::Fillet { .. }) { &d.missing_edges } else { &[] };
        let expanded = inp.multi.then(|| crate::dialogs_frame::folds_own_rows(&d.kind, i).unwrap_or(d.listed == Some(i)));
        let show_list = inp.multi
            && d.listed == Some(i)
            && (!inp.items.is_empty() || !missing.is_empty())
            && !crate::boundary_curves::lists_curves(&d.boundary_groups, s, &d.kind, &d.inputs, i)
            && !crate::dialogs_surface::split_tool_cards(s, &d.kind, &d.inputs, i);
        let faces = if i == 0 && show_list { shell.as_deref() } else { None };
        let listing = (show_list && faces.is_none()).then(|| pick_list::Listing::get(d, s, i, inp));
        let gone = if show_list { missing.len() } else { 0 };
        let item_at = |index: usize| {
            let index = index.checked_sub(gone)?;
            faces.and_then(|rows| rows.get(index)).or_else(|| listing.as_ref()?.item(index, &inp.items))
        };
        let label_at = |index: usize| {
            if let Some(point) = missing.get(index).filter(|_| index < gone) {
                return missing_edge_label(s, *point);
            }
            let index = index.saturating_sub(gone);
            let label = |item: &Sel| selection_row_parts(s, names, d, inp, item).0;
            if let Some(listing) = &listing {
                listing.label(index, &inp.items, label)
            } else {
                faces.and_then(|rows| rows.get(index)).map(label).unwrap_or_default()
            }
        };
        let detail_at = |index: usize| item_at(index).and_then(|item| selection_row_parts(s, names, d, inp, item).1);
        let tone_at =
            |index: usize| item_at(index).map_or(solidcraft_ui_intent::form::PickTone::Normal, |item| selection_row_parts(s, names, d, inp, item).2);
        let count = gone + faces.map_or_else(|| listing.as_ref().map_or(0, |rows| rows.len()), <[Sel]>::len);
        // The row of the item lit from the view (under the pointer there, or clicked again).
        let lit = d
            .view_hover
            .as_ref()
            .or(d.marked.as_ref())
            .filter(|(j, _)| *j == i)
            .and_then(|(_, item)| (0..count).find(|&row| item_at(row) == Some(item)));
        let turn_at = |index: usize| item_at(index).and_then(|item| crate::dialogs_frame::row_turn(s, &d.kind, i, item));
        let mut outcome = solidcraft_ui_intent::form::PickOutcome::default();
        let pick = solidcraft_ui_intent::form::GeometryPick {
            label: inp.label,
            prompt: &text.prompt,
            help: &text.help,
            active,
            filled: text.filled,
            available: enabled,
            clearable: text.clearable,
            expanded,
            chain: inp.chain,
            listed: (count != 0).then_some(solidcraft_ui_intent::form::PickList {
                count,
                label: &label_at,
                detail: Some(&detail_at),
                tone: Some(&tone_at),
                missing: gone,
                lit,
                turn: Some(&turn_at),
            }),
            colour: None,
        };
        let id = format!("pick_{i}");
        let field = crate::tool_form::Field::accessory(&id, crate::tool_form::Accessory::GeometryPick(&pick, &mut outcome));
        let field = if let Some(tip) = inp.tip { field.with_help(solidcraft_ui_text::tr_by_id(tip)) } else { field };
        crate::tool_form::render(ui, [field]);
        let single = if inp.multi { None } else { inp.items.first() };
        surrender |= events.note((i, inp.label), &outcome, single, gone, |row| item_at(row).cloned());
    }
    if surrender {
        surrender_keyboard_focus(ui);
    }
    if apply_pick_events(d, s, events) {
        ui.ctx().request_repaint();
    }
}

/// A pick box a control shows, worked out before the dialog's own rows borrow the dialog.
struct PickSlot {
    at: PickAt,
    id: String,
    tip: Option<&'static str>,
    text: PickText,
    available: bool,
    active: bool,
    expanded: Option<bool>,
    chain: Option<bool>,
    single: Option<Sel>,
    listed: Vec<Sel>,
    list_label: Box<dyn Fn(usize) -> String>,
    list_detail: Box<dyn Fn(usize) -> Option<String>>,
    list_tone: Box<dyn Fn(usize) -> solidcraft_ui_intent::form::PickTone>,
    /// Each listed row's own turn, where it has one (`dialogs_frame::row_turn`).
    list_turn: Box<dyn Fn(usize) -> Option<f64>>,
}

impl PickSlot {
    fn pick(&self) -> solidcraft_ui_intent::form::GeometryPick<'_> {
        solidcraft_ui_intent::form::GeometryPick {
            label: self.at.1,
            prompt: &self.text.prompt,
            help: &self.text.help,
            active: self.active,
            filled: self.text.filled,
            available: self.available,
            clearable: self.text.clearable,
            expanded: self.expanded,
            chain: self.chain,
            listed: (!self.listed.is_empty()).then_some(solidcraft_ui_intent::form::PickList {
                count: self.listed.len(),
                label: &*self.list_label,
                detail: Some(&*self.list_detail),
                tone: Some(&*self.list_tone),
                missing: 0,
                lit: None,
                turn: Some(&*self.list_turn),
            }),
            colour: None,
        }
    }

    fn field<'a>(
        &'a self,
        pick: &'a solidcraft_ui_intent::form::GeometryPick<'a>,
        outcome: &'a mut solidcraft_ui_intent::form::PickOutcome,
    ) -> crate::tool_form::Field<'a> {
        let field = crate::tool_form::Field::accessory(&self.id, crate::tool_form::Accessory::GeometryPick(pick, outcome));
        if let Some(tip) = self.tip { field.with_help(solidcraft_ui_text::tr_by_id(tip)) } else { field }
    }
}

/// The labels the fields reveal, in the order [`with_picks`] places them: a group's children's
/// before its own.
fn revealed<'a>(fields: &[crate::tool_form::Field<'a>], labels: &mut Vec<&'a str>) {
    for field in fields {
        revealed(field.children(), labels);
        labels.extend_from_slice(field.reveals);
    }
}

/// Put each revealed pick right after the field that reveals it, children included.
fn with_picks<'f>(
    fields: Vec<crate::tool_form::Field<'f>>,
    picks: &mut impl Iterator<Item = Option<crate::tool_form::Field<'f>>>,
) -> Vec<crate::tool_form::Field<'f>> {
    let mut out = Vec::with_capacity(fields.len());
    for mut field in fields {
        if let Some(children) = field.children_mut() {
            *children = with_picks(std::mem::take(children), picks);
        }
        let count = field.reveals.len();
        out.push(field);
        out.extend(picks.take(count).flatten());
    }
    out
}

/// The pick boxes controls show (Extrude's To Object under its Extent Type), worked out before
/// the dialog's own rows borrow the dialog. The host holds them while those rows are presented
/// ([`tool_body::ToolBody::hold_picks`]) and puts each one right under the field that reveals it
/// ([`crate::tool_form::Field::reveals`]). [`PickSlots::finish`] then presents any box no field
/// revealed, moves the active pick off a box that did not show, and does what the boxes were
/// asked for.
pub struct PickSlots {
    slots: Vec<PickSlot>,
    /// The labels of every box worked out this frame.
    labels: Vec<&'static str>,
    events: PickEvents,
    /// The labels of the boxes their controls keep out of sight this frame.
    hidden: Vec<&'static str>,
    /// The labels of the boxes presented this frame.
    shown: Vec<&'static str>,
    surrender: bool,
}

impl PickSlots {
    /// `keyboard`: a text field holds the keyboard, so no pick box looks active.
    pub(crate) fn new(d: &Dialog, s: &Session, names: crate::prefs::OriginPlaneNames, keyboard: bool) -> PickSlots {
        let unresolved_axis = unresolved_coil_axis(d, s);
        let skip = d.pattern_skip_active();
        let mut slots = Vec::new();
        for (i, inp) in d.inputs.iter().enumerate().filter(|(_, inp)| inp.follows_control && !matches!(d.kind, Kind::Text(_))) {
            let shown = inp.multi && d.listed == Some(i) && !inp.items.is_empty();
            let listing = shown.then(|| pick_list::Listing::get(d, s, i, inp));
            let rows = listing.as_ref().map_or(0, |l| l.len());
            let listed: Vec<Sel> = (0..rows).filter_map(|row| listing.as_ref()?.item(row, &inp.items).cloned()).collect();
            let labels: Vec<String> = listing.as_ref().map_or_else(Vec::new, |l| {
                (0..rows).map(|row| l.label(row, &inp.items, |item: &Sel| selection_row_parts(s, names, d, inp, item).0)).collect()
            });
            let details: Vec<Option<String>> = listed.iter().map(|item| selection_row_parts(s, names, d, inp, item).1).collect();
            let tones: Vec<solidcraft_ui_intent::form::PickTone> = listed.iter().map(|item| selection_row_parts(s, names, d, inp, item).2).collect();
            let turns: Vec<Option<f64>> = listed.iter().map(|item| crate::dialogs_frame::row_turn(s, &d.kind, i, item)).collect();
            slots.push(PickSlot {
                at: (i, inp.label),
                id: format!("pick_{}", inp.label),
                tip: inp.tip,
                text: pick_text(d, s, names, i, inp, None, unresolved_axis),
                available: crate::dialogs_assembly::alignment_input_available(d, i),
                active: i == d.active && !keyboard && !skip,
                expanded: inp.multi.then(|| crate::dialogs_frame::folds_own_rows(&d.kind, i).unwrap_or(d.listed == Some(i))),
                chain: inp.chain,
                single: if inp.multi { None } else { inp.items.first().cloned() },
                list_turn: Box::new(move |row| turns.get(row).copied().flatten()),
                listed,
                list_label: Box::new(move |row| labels.get(row).cloned().unwrap_or_default()),
                list_detail: Box::new(move |row| details.get(row).cloned().flatten()),
                list_tone: Box::new(move |row| tones.get(row).copied().unwrap_or_default()),
            });
        }
        let labels: Vec<&'static str> = slots.iter().map(|slot| slot.at.1).collect();
        PickSlots { slots, labels, events: PickEvents::default(), hidden: Vec::new(), shown: Vec::new(), surrender: false }
    }

    fn take(&mut self, label: &str) -> Option<PickSlot> {
        let at = self.slots.iter().position(|slot| slot.at.1 == label)?;
        Some(self.slots.swap_remove(at))
    }

    fn put(&mut self, slot: PickSlot, outcome: &solidcraft_ui_intent::form::PickOutcome) {
        let PickSlot { at, single, listed, .. } = slot;
        if outcome.shown {
            self.shown.push(at.1);
        }
        self.surrender |= self.events.note(at, outcome, single.as_ref(), 0, |row| listed.get(row).cloned());
    }

    /// Present `fields` with `show`, each revealed pick right after the field that reveals it.
    pub(crate) fn present<'a, R>(
        &mut self,
        fields: impl IntoIterator<Item = crate::tool_form::Field<'a>>,
        show: impl FnOnce(Vec<crate::tool_form::Field<'_>>) -> R,
    ) -> R {
        let fields: Vec<_> = fields.into_iter().collect();
        let mut labels = Vec::new();
        revealed(&fields, &mut labels);
        if labels.is_empty() {
            return show(fields);
        }
        let taken: Vec<Option<PickSlot>> = labels.iter().map(|label| self.take(label)).collect();
        let picks: Vec<_> = taken.iter().map(|slot| slot.as_ref().map(PickSlot::pick)).collect();
        let mut outcomes: Vec<solidcraft_ui_intent::form::PickOutcome> = labels.iter().map(|_| Default::default()).collect();
        let result = {
            let mut extra =
                taken.iter().zip(&picks).zip(outcomes.iter_mut()).map(|((slot, pick), outcome)| Some(slot.as_ref()?.field(pick.as_ref()?, outcome)));
            show(with_picks(fields, &mut extra))
        };
        drop(picks);
        for (slot, outcome) in taken.into_iter().zip(&outcomes) {
            if let Some(slot) = slot {
                self.put(slot, outcome);
            }
        }
        result
    }

    /// The controls keep these boxes out of sight for now.
    pub(crate) fn hide(&mut self, labels: &[&'static str]) {
        self.hidden.extend_from_slice(labels);
    }

    /// Present, at the end of the form, any box no field revealed, so it stays reachable; count
    /// them as `dialog:unplaced_picks` for the checks. A box that did not show stops being the
    /// active pick, so the next click in the view goes to one the user can see. Then do what the
    /// boxes were asked for.
    pub(crate) fn finish(mut self, d: &mut Dialog, host: &mut impl tool_body::ToolBody, s: &Session) {
        let unplaced: Vec<&'static str> = self.slots.iter().map(|slot| slot.at.1).filter(|label| !self.hidden.contains(label)).collect();
        crate::scenario::publish_count("dialog:unplaced_picks", unplaced.len() as f64);
        for label in unplaced {
            if let Some(slot) = self.take(label) {
                let mut outcome = solidcraft_ui_intent::form::PickOutcome::default();
                let pick = slot.pick();
                host.show([slot.field(&pick, &mut outcome)]);
                self.put(slot, &outcome);
            }
        }
        if self.surrender {
            host.clear_focus();
        }
        let repaint = !self.events.drawn.is_empty() && apply_pick_events(d, s, self.events);
        // A box that existed but did not show (a closed section, a mode without it) is no place
        // for the next pick. One a control added this frame shows from the next frame.
        let hidden = |inp: &SelInput| inp.follows_control && self.labels.contains(&inp.label) && !self.shown.contains(&inp.label);
        if d.inputs.get(d.active).is_some_and(hidden) {
            let visible = |inp: &&SelInput| !hidden(inp);
            d.active = d
                .inputs
                .iter()
                .position(|inp| visible(&inp) && inp.items.is_empty())
                .or_else(|| d.inputs.iter().position(|inp| visible(&inp)))
                .unwrap_or(0);
        }
        let added = d.inputs.iter().any(|inp| inp.follows_control && !self.labels.contains(&inp.label));
        if repaint || added {
            host.request_repaint();
        }
    }
}

/// Changing a Hole's Target Bodies drops any saved wildcard (`participants: ["*"]`) preserved from
/// Edit Feature so a subsequent clear returns to automatic scoping (#25466).
fn clear_hole_saved_targets(d: &mut Dialog, index: usize) {
    if matches!(d.kind, Kind::Hole { .. }) && d.inputs.get(index).is_some_and(|i| i.label == targets::TARGETS) {
        d.extra.remove("participants");
    }
}

/// The clear button of input `i`: its picks go and it becomes the active, waiting input.
pub(crate) fn clear_input(d: &mut Dialog, i: usize) {
    crate::dialogs_assembly::clear_alignment(&mut d.kind, i);
    if let Some(key) = stored_input_reference_key(d, i) {
        d.extra.remove(key);
    }
    // A cleared Living Hinge Anchor (input 2) drops the anchor an edit loaded with it.
    if matches!(d.kind, Kind::LivingHinge(_)) && i == 2 {
        d.extra.remove("anchor");
    }
    crate::dialogs_cell_grid::input_touched(&d.kind, &mut d.extra, i);
    clear_hole_saved_targets(d, i);
    if d.listed == Some(i) {
        d.listed = None;
        d.list_hover = None;
    }
    let Some(inp) = d.inputs.get_mut(i) else { return };
    inp.items.clear();
    if i == 0 {
        d.profile_selection_changed = true;
        d.picked_edges.clear();
        d.missing_edges.clear();
    }
    d.active = i;
    d.awaiting_pick = true;
    d.pick_refused = None;
}

/// The distance types a rectangular pattern direction offers, in the order of
/// [`PatternDistance`]'s words: the solid and the sketch Rectangular Pattern windows show the same.
pub(crate) const PATTERN_DISTANCES: [(PatternDistance, &str); 4] = [
    (PatternDistance::CountSpacing, "ui.pattern_count_spacing"),
    (PatternDistance::CountExtent, "ui.pattern_count_extent"),
    (PatternDistance::SpacingExtent, "ui.pattern_spacing_extent"),
    (PatternDistance::CountList, "ui.pattern_count_list"),
];

pub(crate) const SOLID_PATTERN_DISTANCES: [(PatternDistance, &str); 5] =
    [PATTERN_DISTANCES[0], PATTERN_DISTANCES[1], (PatternDistance::CountTotal, "ui.pattern_count_total"), PATTERN_DISTANCES[2], PATTERN_DISTANCES[3]];

/// A rectangular pattern direction's distance type (`index` 0 or 1), from the dialog's extra
/// parameters (#8523); count and spacing until one is chosen.
pub(crate) fn pattern_distance(extra: &serde_json::Map<String, Value>, index: usize) -> PatternDistance {
    let key = if index == 0 { "distance1" } else { "distance2" };
    extra.get(key).and_then(Value::as_str).and_then(PatternDistance::from_word).unwrap_or_default()
}

/// One rectangular pattern direction's values (`k` "1" or "2") as its distance type uses them:
/// the count, the spacing, the extent and the spacing list as typed.
fn pattern_values(
    doc: &solidcraft_engine::doc::Document,
    p: &mut Value,
    k: &str,
    distance: PatternDistance,
    (count, spacing, extent, list): (&str, &str, &str, &str),
) {
    if distance.uses_count() {
        p[format!("count{k}")] = json!(count);
    }
    if distance.uses_spacing() {
        p[format!("spacing{k}")] = json!(spacing);
    }
    if distance.uses_extent() {
        p[format!("extent{k}")] = json!(extent);
    }
    if distance.uses_list() {
        p[format!("spacing_list{k}")] = json!(spacing_list_values(doc, list));
    }
}

/// A new pattern's spacing list: two gaps in the design unit.
fn default_spacing_list(s: &Session) -> String {
    format!("{}; {}", length_default(s, "10"), length_default(s, "20"))
}

/// The gaps of a spacing list typed in the dialog (separated by semicolons, so a decimal comma
/// stays in its number), each with the design unit made explicit as other length fields are.
pub(crate) fn spacing_list_values(doc: &solidcraft_engine::doc::Document, text: &str) -> Vec<String> {
    text.split(';').map(str::trim).filter(|gap| !gap.is_empty()).map(|gap| crate::length_input::expression(doc, gap, ValueKind::Length)).collect()
}

/// A saved spacing list as the dialog shows it; a bare number reads as millimetres in a design
/// with another unit, as other length fields do.
fn spacing_list_text(doc: &solidcraft_engine::doc::Document, list: &[solidcraft_engine::doc::Expr]) -> String {
    let shown = |gap: &str| if crate::length_input::unit(doc) != "mm" { crate::length_input::stored(doc, gap) } else { gap.to_string() };
    list.iter().map(|gap| shown(gap)).collect::<Vec<_>>().join("; ")
}

/// Solid patterns use the same source-fixed slot ordering and controls as sketch patterns.
fn solid_pattern_alignment_row(host: &mut impl tool_body::ToolBody, extra: &mut serde_json::Map<String, Value>, index: usize) {
    use solidcraft_engine::sketch::PatternAlignment;
    let (label, alignment_key, reversed_key) =
        if index == 0 { ("Alignment", "alignment", "reversed") } else { ("Alignment 2", "alignment2", "reversed2") };
    let alignment = extra.get(alignment_key).cloned().and_then(|v| serde_json::from_value::<PatternAlignment>(v).ok()).unwrap_or_default();
    let mut reversed = extra.get(reversed_key).and_then(Value::as_bool).unwrap_or(false);
    // Retain programmatic Left placement until the user changes its alignment.
    let mut centered = alignment == PatternAlignment::Center;
    let was_centered = centered;
    tool_body::render(
        host,
        [crate::tool_form::Field::control(
            alignment_key,
            crate::tool_form::Control::Toggles {
                label,
                items: vec![("Flip direction", "pattern_flip", &mut reversed), ("Center", "pattern_center", &mut centered)],
            },
        )],
    );
    extra.insert(reversed_key.into(), json!(reversed));
    if centered != was_centered {
        extra.insert(alignment_key.into(), json!(if centered { PatternAlignment::Center } else { PatternAlignment::Right }));
    }
}

/// A refusal that only says nothing is picked yet ("Select the curves to offset first", "select the
/// corner to cut first"): guidance, not a failure. The sources word it with or without a capital.
fn awaiting_selection(error: &str) -> bool {
    error.get(..7).is_some_and(|start| start.eq_ignore_ascii_case("select "))
}

/// A dialog's refusal that names what to pick ("select the plane first", "pick an axis").
fn missing_pick(error: &str) -> bool {
    awaiting_selection(error) || error.get(..5).is_some_and(|start| start.eq_ignore_ascii_case("pick "))
}

/// A refusal that is guidance, not a failure of the design, so the dialog offers nothing to
/// report (#10181): the command is not available here, the pick is in the sketch already, or
/// Frame Member took back a pick that would make it fail.
fn context_refusal(app: &SolveApp, d: &Dialog, error: &str) -> bool {
    already_linked(error) || command_disabled(app, d, error) || crate::dialogs_frame::refused_pick(error) || feature_pick_refusal(error)
}

/// A body-or-feature input's refusal of a feature that produces no bodies or comes at or after the
/// edited feature in the timeline: guidance, not a failure of the design.
fn feature_pick_refusal(error: &str) -> bool {
    error.ends_with(" produces no bodies") || error.ends_with(" in the timeline")
}

/// Project's or Intersect's refusal of a pick the sketch already holds ("already intersected into
/// this sketch: sketch curve l1"): guidance too, the pick is in the sketch already.
fn already_linked(error: &str) -> bool {
    ["already projected into this sketch", "already intersected into this sketch"].iter().any(|k| error.contains(k))
}

/// A refusal that says the command is not available in this context ("`sketch.project` is not
/// available right now: no sketch is being edited"): the engine's own `Disabled` refusal for the
/// command this dialog runs, so the sketch ended or the mode changed under it.
fn command_disabled(app: &SolveApp, d: &Dialog, error: &str) -> bool {
    let Some(id) = d.command() else { return false };
    let Some(spec) = solidcraft_engine_app::find_command(id) else { return false };
    spec.disabled_refusal(&app.session).is_some_and(|refusal| refusal == error)
}

/// OK's refusal while an edited Fillet or Chamfer still lists saved edges that no longer exist
/// (#26245). Shown as `ui.fillet_missing_edges` with the count, beside the button that drops them
/// and applies.
pub(crate) const MISSING_EDGES: &str = "some saved edges no longer exist";

/// Whether OK has to ask first: the Fillet or Chamfer lists missing saved edges.
fn holds_missing_edges(d: &Dialog) -> bool {
    matches!(d.kind, Kind::Fillet { .. }) && !d.missing_edges.is_empty()
}

/// A missing saved edge's row in the Edges list: where it was picked, in the design's length unit.
fn missing_edge_label(s: &Session, p: Vec3) -> String {
    let at = [p.x, p.y, p.z].map(|v| crate::length_input::shown(&s.doc, v)).join(", ");
    tr!("ui.fillet_missing_edge", point = &at)
}

pub(crate) fn error_rows(app: &mut SolveApp, ctx: &egui::Context, d: &mut Dialog, ui: &mut egui::Ui) {
    use crate::tool_form::{Content, Field, render, render_region};
    if matches!(d.kind, Kind::SketchModify(_))
        && d.previews()
        && let Err(error) = apply_commands(app, d)
    {
        d.refuse(app, error);
    }
    // A taken name typed for a new or edited feature (an Extrude's here, #18668) is refused by `apply_commands` before any preview runs (#18668), so
    // it is said here; its other refusals (a missing profile) keep their own way of showing.
    if (matches!(d.kind, Kind::Extrude { .. }) || dense::names_when_new(d))
        && d.previews()
        && let Err(error) = apply_commands(app, d)
        && error.starts_with("another feature is called")
    {
        d.refuse(app, error);
    }
    let shown_id = egui::Id::unique("sc_dialog_refusal_shown");
    if d.error.is_none() && app.preview.error.is_none() {
        ui.data_mut(|m| m.remove::<String>(shown_id));
    }
    // A click the waiting pick field does not take: what that field is for, plainly (#10428).
    // Under the fold in a short window, a new note scrolls into view once, as a refusal does.
    let note_shown_id = egui::Id::unique("sc_dialog_pick_refused_shown");
    if let Some(id) = d.pick_refused.filter(|_| d.error.is_none() && app.preview.error.is_none()) {
        let note = render_region(ui, [Field::hint("pick_refused", solidcraft_ui_text::tr_by_id(id)).target("dialog:pick_refused")]);
        if ui.data(|m| m.get_temp::<&'static str>(note_shown_id)) != Some(id) {
            ui.scroll_to_rect(note, None);
            ui.data_mut(|m| m.insert_temp(note_shown_id, id));
        }
    } else {
        ui.data_mut(|m| m.remove::<&'static str>(note_shown_id));
    }
    if let Some(error) = d.error.as_ref().or(app.preview.error.as_ref()).cloned() {
        // "Select the curves to offset first" is not a failure: nothing is picked yet. The header hint
        // and the disabled OK already say so, so it is not drawn as a red error with an issue button.
        if matches!(d.kind, Kind::SketchModify(_)) && awaiting_selection(&error) {
            return;
        }
        // Other dialogs say so on OK ("select a plane first", "pick an axis"): that is what is
        // left to pick, not a failure, so it is shown plainly, with no Create Issue (#3292, #3773).
        // An operation on a part the kernel refuses: the part, what is wrong with it, and what
        // to do, instead of the kernel's words and an issue report.
        if !missing_pick(&error)
            && error != MISSING_EDGES
            && let Some(part) = refused_operand(app, d)
        {
            if let Some(face) = part.face {
                crate::refused_part::ring(app, &part.body, face);
            }
            let operation =
                dialog_commands(app, d).ok().and_then(|c| c.iter().find_map(|(_, p)| p.get("operation").and_then(Value::as_str).map(str::to_string)));
            let message = crate::refused_part::message(&part, operation.as_deref());
            let (mut repair, mut show) = (false, false);
            let enabled = solidcraft_engine_app::find_command(crate::refused_part::REPAIR).is_some_and(|c| c.info(&app.session).enabled);
            let mut fields = vec![
                Field::content("error", Content::Error(&message)),
                Field::action("repair_part", tr!("refused.repair"), enabled, &mut repair).target("dialog:repair_part"),
            ];
            if part.face.is_some() {
                fields.push(Field::action("show_face", tr!("refused.show_face"), true, &mut show).target("dialog:show_face"));
            }
            render(ui, fields);
            if repair {
                crate::refused_part::repair(app, &part.body);
            }
            if show {
                crate::refused_part::show_face(app, &part);
            }
            return;
        }
        // A command that is not available in this context ("`sketch.project` is not available
        // right now: no sketch is being edited") is guidance too: the context went away, not the
        // design, so there is nothing to report (#10181).
        // A pick or drag that a hole's reference edge cannot follow is refused with what to do
        // instead: guidance as well.
        let rect = if missing_pick(&error) {
            render_region(ui, [Field::hint("missing_pick", &shown_error(&error))])
        } else if error == MISSING_EDGES {
            // Saved edges an upstream edit removed: what to do, and the one click that does it
            // (#26245). Guidance, not a failure of the design: nothing to report.
            let count = d.missing_edges.len().to_string();
            let message = tr!("ui.fillet_missing_edges", count = &count);
            let mut drop = false;
            let rect = render_region(
                ui,
                [
                    Field::hint("missing_edges", &message).target("dialog:missing_edges"),
                    Field::action("drop_missing_edges", tr!("ui.fillet_drop_missing_edges"), true, &mut drop).target("dialog:drop_missing_edges"),
                ],
            );
            if drop {
                d.missing_edges.clear();
                d.error = None;
                d.refused = None;
                d.confirm = true;
                ctx.request_repaint();
                return;
            }
            rect
        } else if error == crate::hole_place::HELD_OFF_ITS_LINE {
            render_region(ui, [Field::hint("held_off_its_line", &shown_error(&error))])
        } else if context_refusal(app, d, &error) {
            render_region(ui, [Field::hint("context", &shown_error(&error))])
        } else if matches!(d.kind, Kind::Sheet(crate::dialogs_sheet::Sm::Hardware { .. })) && crate::dialogs_sheet::hardware_refusal(&error) {
            // A sheet too thin for the hardware, a size the table lacks: what to change, not a failure
            // of the design, so there is nothing to report.
            render_region(ui, [Field::content("hardware_refusal", Content::Error(&shown_error(&error)))])
        } else {
            // A fillet's refusal reads in plain words, or not at all where its Setback field already
            // says what is wrong; the kernel's own text stays in the hover text, Copy Details and the
            // issue report. When SMLib reports the largest fitting size, the dialog names it and asks
            // the user whether to apply it (#10849).
            let setback_in_field = d.extra.get("setbacks").is_none();
            let single_radius = !matches!(d.extra.get("type").and_then(Value::as_str), Some("variable" | "spline" | "two_distance"));
            let plain = if matches!(d.kind, Kind::Fillet { chamfer: false, .. }) { fillet_plain_error(&error, setback_in_field) } else { None };
            let repair_operand = dialog_commands(app, d).ok().and_then(|c| {
                let names = crate::refused_part::operands(app, &c, &d.items());
                let world = crate::open_meshing::session_world(&app.session);
                crate::refused_part::needs_repair_among(&app.session.model, &world, names.iter().map(String::as_str))
            });
            let detail = shown_error(&error);
            let fit = match &plain {
                Some(FilletRefusal::FitSize { size_mm }) => Some(crate::length_input::shown(&app.session.doc, *size_mm)),
                _ => None,
            };
            let msg = match &plain {
                Some(FilletRefusal::Plain(words)) => Some(words.clone()),
                Some(FilletRefusal::FitSize { .. }) => fit.as_ref().map(|size| tr!("ui.fillet_error_too_large_fit", size = size)),
                Some(FilletRefusal::InField) => None,
                None => Some(detail.clone()),
            };
            let (mut apply_fit, mut copy, mut repair, mut report) = (false, false, false, false);
            let mut fields = Vec::new();
            if let Some(message) = &msg {
                fields.push(Field::content("error", Content::Error(message)).with_help(&detail));
            }
            let fit_label = fit.as_ref().map(|size| tr!("ui.fillet_use_fit_size", size = size));
            if let Some(label) = fit_label.as_ref().filter(|_| single_radius) {
                fields.push(
                    Field::action("use_fit_size", label, true, &mut apply_fit)
                        .target("dialog:use_fit_size")
                        .with_help(tr!("ui.fillet_use_fit_size_tip")),
                );
            }
            if plain.is_some() {
                fields.push(
                    Field::action("copy_details", tr!("ui.copy_details"), true, &mut copy)
                        .target("dialog:copy_details")
                        .with_help(tr!("ui.copy_details_tip")),
                );
            }
            if !matches!(plain, Some(FilletRefusal::InField)) {
                if repair_operand.is_some() {
                    let enabled = solidcraft_engine_app::find_command(crate::refused_part::REPAIR).is_some_and(|c| c.info(&app.session).enabled);
                    fields.push(Field::action("repair_part", tr!("refused.repair"), enabled, &mut repair).target("dialog:repair_part"));
                }
                fields.push(Field::action("issue", "Create Issue…", true, &mut report).target("dialog:create_issue"));
            }
            let rect = render_region(ui, fields);
            if copy {
                ui.ctx().copy_text(error.clone());
            }
            if report {
                crate::issue_report::begin(app, ctx, Some(d), Some(&error));
            }
            let apply_fit = fit.filter(|_| apply_fit);
            let run_repair = repair_operand.filter(|_| repair);
            if let Some(body_name) = run_repair {
                crate::refused_part::repair(app, &body_name);
                return;
            }
            if let Some(fit_text) = apply_fit {
                if let Kind::Fillet { radius, .. } = &mut d.kind {
                    *radius = fit_text;
                }
                d.error = None;
                d.refused = None;
                app.preview.error = None;
                ctx.request_repaint();
                return;
            }
            rect
        };
        // The refusal comes last in the dialog, under the fold when the fields fill it: only its
        // first line showed, or none, and no Create Issue (#8454). The dialog scrolls a new one
        // into view once: on OK at once, a preview's once no field is being typed in (so the
        // field never moves away while it is typed in).
        let typing = ui.ctx().memory(|m| m.focused().is_some());
        if reveal_refusal(d.error.as_ref() == Some(&error), typing, ui.data(|m| m.get_temp::<String>(shown_id)).as_deref(), &error) {
            // The remedy for an unknown name sits by its editor. Scrolling to the
            // bottom error instead can hide both the editor and its action on Enter. Edit Joint
            // says what to pick again beside its picks: that line is brought into view instead,
            // from above or below (#32614).
            let lost_pick = crate::dialogs_assembly::names_lost_pick(d, &error).then(|| crate::scenario::rect_of("dialog:joint_error_0")).flatten();
            if let Some(offer) = crate::scenario::rect_of("dialog:create_variable") {
                ui.scroll_to_rect(offer, Some(egui::Align::Center));
            } else if let Some(line) = lost_pick {
                ui.scroll_to_rect(line, None);
            } else {
                ui.scroll_to_rect(rect, None);
            }
            ui.data_mut(|m| m.insert_temp(shown_id, error));
        }
    }
}

/// How the Fillet dialog shows a kernel refusal ([`fillet_plain_error`]).
#[derive(Debug, PartialEq)]
pub(crate) enum FilletRefusal {
    /// In these plain words.
    Plain(String),
    /// Too large for the faces beside the edges, with SMLib's largest fitting size (mm), so the
    /// dialog names it and asks the user whether to apply it (#10849).
    FitSize { size_mm: f64 },
    /// Not again: the Setback field already flags the value and names the least it takes.
    InField,
}

/// A fillet's refusal by the kernel in plain words, for the dialog: what happened and what may
/// help, without SMLib's status codes, its check's test list or the command's parameter names;
/// a setback short of the least is left to the Setback field (`setback_in_field`: the setback
/// came from it, so it is flagged there). `None` for a refusal that is no kernel failure (an
/// expression, a pick), shown as it is.
pub(crate) fn fillet_plain_error(error: &str, setback_in_field: bool) -> Option<FilletRefusal> {
    // The kernel's refusals as the timeline records them (`KernelError`, `blend_smlib`).
    if setback_in_field && error.contains("the setback must be more than") {
        return Some(FilletRefusal::InField);
    }
    // A setback too short for its corner's patch: the least that builds, as the kernel names it
    if let Some((_, rest)) = error.split_once(solidcraft_engine::kernel::SETBACK_AT_LEAST)
        && let Some(least) = rest.split_once(" mm").map(|(n, _)| n.trim()).filter(|n| n.parse::<f64>().is_ok())
    {
        return Some(FilletRefusal::Plain(tr!("ui.fillet_error_setback_short", least = &format!("{least} mm"))));
    }
    let too_large = error.contains("larger than the faces beside its edges allow") || error.contains("into the hollow");
    // The kernel tried smaller radii down to its least and none built: no radius is the cause, so
    // a smaller one, or Largest radius, is no advice (the full refusal stays under Copy details).
    let none_fits = too_large && (error.contains("no smaller radius builds either") || error.contains("sizes tried builds"));
    // The kernel says no size builds at all (a convex and a concave round meeting at a vertex,
    // #10876; a face narrowing to a point): another radius is no advice either (#28674).
    let any_size = error.contains("at any size") || error.contains("of any size fits");
    let fit_mm = solidcraft_engine::kernel::named_blend_fit(error).and_then(solidcraft_engine::kernel::BlendFit::length_mm);
    let corner = error.contains("setback") || error.contains("G2 corner") || error.contains("corner patch");
    let kernel = error.contains("SMLib")
        || error.contains("the operation failed")
        || error.contains("not supported yet")
        || error.contains("kernel internal error")
        || error.contains("the rounds would leave openings");
    if none_fits || (any_size && kernel) {
        Some(FilletRefusal::Plain(tr!("ui.fillet_error_no_radius").to_string()))
    } else if too_large {
        match fit_mm {
            Some(size_mm) => Some(FilletRefusal::FitSize { size_mm }),
            None => Some(FilletRefusal::Plain(tr!("ui.fillet_error_too_large").to_string())),
        }
    } else if corner && kernel {
        Some(FilletRefusal::Plain(tr!("ui.fillet_error_corner").to_string()))
    } else if kernel {
        Some(FilletRefusal::Plain(tr!("ui.fillet_error_failed").to_string()))
    } else {
        None
    }
}

/// The part a failed dialog's operation uses that the kernel refused, if one did.
fn refused_operand(app: &SolveApp, d: &Dialog) -> Option<crate::refused_part::RefusedPart> {
    let commands = dialog_commands(app, d).unwrap_or_default();
    let names = crate::refused_part::operands(app, &commands, &d.items());
    crate::refused_part::refused_among(&app.session.model.state(), names.iter().map(String::as_str))
}

/// Whether a dialog scrolls `error` into view this frame: once per refusal, a refusal on OK at once
/// and a preview's once no field is typed in.
fn reveal_refusal(on_ok: bool, typing: bool, shown: Option<&str>, error: &str) -> bool {
    (on_ok || !typing) && shown != Some(error)
}

/// A refusal as the dialog shows it: without the engine's "invalid parameters for `id`: "
/// prefix (the dialog already names the command), and in the interface language when the
/// message is in the catalogs.
fn shown_error(error: &str) -> String {
    let msg = error.strip_prefix("invalid parameters for `").and_then(|rest| rest.split_once("`: ")).map_or(error, |(_, msg)| msg);
    crate::i18n::tr_diagnostic(solidcraft_ui_text::tr_label(msg))
}

/// The design as the quick readout keys its measurement: the document, its address and the
/// model's revision (selecting or hiding an item leaves it).
pub(crate) fn measured_design(s: &solidcraft_engine::Session) -> (String, usize, u64) {
    (s.document_id.clone(), std::sync::Arc::as_ptr(&s.doc) as usize, s.model_revision())
}

/// Find the Boundary Fill cells again when the tool bodies or the design changed (keeping the
/// choices of cells that are still there): OK never fills cells of the tools as they were.
fn update_fill_cells(app: &SolveApp, d: &mut Dialog) {
    let tools: Vec<Sel> = sels(d, 0).to_vec();
    let now = Some(measured_design(&app.session));
    let Kind::BoundaryFill { cells, of, at, .. } = &mut d.kind else { return };
    if *of == tools && *at == now {
        return;
    }
    *at = now;
    // Editing: the tools as they were before this feature (it may have removed them).
    let st = match d.editing {
        Some((id, _)) => {
            solidcraft_engine::doc::world_state(&app.session.doc, &app.session.model.state_before(id)).map(std::sync::Arc::new).unwrap_or_default()
        }
        None => crate::open_meshing::session_world(&app.session),
    };
    let names = resolve_sel_body_names(&app.session.doc, &st, &tools);
    let planes = fill_planes(&app.session, &tools);
    let found = fill_cells(&st, &names, &planes);
    // A cell still there keeps its tick or untick. A new one is ticked while none was.
    let fresh = !cells.iter().any(|c| c.2);
    *cells = found
        .into_iter()
        .map(|(p, label)| {
            let ticked = cells.iter().find(|c| c.1 == label).map_or(fresh, |c| c.2);
            (p, label, ticked)
        })
        .collect();
    *of = tools;
}

/// Feature name, status detail, and visual tone for a picked feature in a body-or-feature input.
fn feature_body_row(s: &Session, d: &Dialog, id: u64) -> (String, String, solidcraft_ui_intent::form::PickTone) {
    use solidcraft_ui_intent::form::PickTone;
    let st = match d.editing {
        Some((eid, _)) => s.model.state_before(eid),
        None => s.model.state(),
    };
    let name = s.doc.feature(id).map(|f| f.name.clone()).unwrap_or_else(|| format!("Feature {id}"));
    match s.doc.feature(id) {
        None => (name, "missing feature".into(), PickTone::Error),
        Some(f) if f.suppressed => (name, "Feature (suppressed)".into(), PickTone::Warning),
        Some(_) => {
            let count = st.feature_body_names(id).len();
            let unit = if count == 1 { "body" } else { "bodies" };
            let tone = if count == 0 { PickTone::Warning } else { PickTone::Normal };
            (name, format!("Feature ({count} {unit})"), tone)
        }
    }
}

/// Structured `(label, detail, tone)` for a row in an expanded picked-item list.
/// Missing static bodies and deleted features show in `PickTone::Error`, while suppressed or
/// 0-body features show in `PickTone::Warning` so broken inputs stand out for one-click removal.
fn selection_row_parts(
    s: &Session,
    names: crate::prefs::OriginPlaneNames,
    d: &Dialog,
    inp: &SelInput,
    item: &Sel,
) -> (String, Option<String>, solidcraft_ui_intent::form::PickTone) {
    use solidcraft_ui_intent::form::PickTone;
    match item {
        Sel::Feature { id } if inp.accept & BODIES != 0 && inp.accept & selection::FEATURES != 0 => {
            let (name, detail, tone) = feature_body_row(s, d, *id);
            (name, Some(detail), tone)
        }
        Sel::Body { name } if inp.accept & BODIES != 0 => {
            let st = match d.editing {
                Some((eid, _)) => s.model.state_before(eid),
                None => s.model.state(),
            };
            let exists = st.body(name).is_some()
                || (!s.doc.occurrences.is_empty() && s.placed_document().body_frames_with_source(&st).iter().any(|(w, ..)| w == name));
            let (detail, tone) = if exists { (None, PickTone::Normal) } else { (Some("missing".into()), PickTone::Error) };
            (name.clone(), detail, tone)
        }
        _ => (selection_label(s, names, d, inp, item), None, PickTone::Normal),
    }
}

/// Extract deduplicated feature ids from `Sel::Feature` entries.
pub(crate) fn sel_feature_ids(items: &[Sel]) -> Vec<u64> {
    let mut ids = Vec::new();
    for sel in items {
        if let Sel::Feature { id } = sel
            && !ids.contains(id)
        {
            ids.push(*id);
        }
    }
    ids
}

/// Write `body_key` (if any bodies are picked) and `feature_key` (if any features are picked)
/// into `p`, optionally excluding `exclude_body` from explicit body names.
pub(crate) fn put_bodies_and_features(p: &mut Value, items: &[Sel], body_key: &str, feature_key: &str, exclude_body: Option<&str>) {
    let bodies: Vec<String> = items.body_names().into_iter().filter(|n| exclude_body.is_none_or(|ex| n != ex)).collect();
    let features = sel_feature_ids(items);
    if !bodies.is_empty() {
        p[body_key] = json!(bodies);
    }
    if !features.is_empty() {
        p[feature_key] = json!(features);
    }
}

/// Build mixed `Sel::Body` + `Sel::Feature` picks for editing a saved feature.
pub(crate) fn body_and_feature_sels(bodies: &[solidcraft_engine::doc::BodyName], features: &[solidcraft_engine::doc::FeatureId]) -> Vec<Sel> {
    bodies.iter().map(|n| Sel::Body { name: n.to_string() }).chain(features.iter().map(|id| Sel::Feature { id: id.0 })).collect()
}

/// Resolve mixed `Sel::Body` + `Sel::Feature` picks to their current live non-envelope body names.
pub(crate) fn resolve_sel_body_names(doc: &solidcraft_engine::doc::Document, st: &solidcraft_engine::doc::ModelState, items: &[Sel]) -> Vec<String> {
    let mut out = Vec::new();
    for sel in items {
        match sel {
            Sel::Body { name } => {
                if !out.contains(name) {
                    out.push(name.clone());
                }
            }
            Sel::Feature { id } if doc.feature(*id).is_some_and(|f| !f.suppressed) => {
                for name in st.feature_body_names(*id) {
                    if !out.iter().any(|s| s == name) {
                        out.push(name.to_string());
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// The cells a set of tool bodies makes: each region inside some of them and outside the rest,
/// as a point inside it and which tools hold it. Found by sampling a grid over the tools.
pub(crate) fn fill_cells(st: &solidcraft_engine::doc::ModelState, tools: &[String], planes: &[(String, cad_values::Plane)]) -> Vec<(Vec3, String)> {
    let bodies: Vec<_> = tools.iter().filter_map(|n| st.body(n).map(|b| (n.clone(), b.mesh()))).take(16).collect();
    if bodies.is_empty() {
        return Vec::new();
    }
    let indexes: Vec<_> = bodies.iter().map(|(_, m)| m.inside_index()).collect();
    let bb = bodies.iter().fold(solidcraft_engine::geom::Aabb3::EMPTY, |b, (_, m)| b.union(&m.bounds()));
    let n = 20;
    if !planes.is_empty() {
        let names: Vec<&str> = bodies.iter().map(|(name, _)| name.as_str()).collect();
        return fill_cells_between(&names, &indexes, &bb, planes, n);
    }
    let at = |i: usize, lo: f64, hi: f64| lo + (hi - lo) * (i as f64 + 0.5) / n as f64;
    // Signature (which tools hold the point) → the points with it.
    let mut groups: Vec<(u32, Vec<Vec3>)> = Vec::new();
    for i in 0..n {
        for j in 0..n {
            for k in 0..n {
                let p = Vec3::new(at(i, bb.min.x, bb.max.x), at(j, bb.min.y, bb.max.y), at(k, bb.min.z, bb.max.z));
                let sig = indexes.iter().enumerate().fold(0u32, |acc, (t, ix)| if ix.contains(p) { acc | (1 << t) } else { acc });
                if sig == 0 {
                    continue;
                }
                match groups.iter_mut().find(|(g, _)| *g == sig) {
                    Some((_, v)) => v.push(p),
                    None => groups.push((sig, vec![p])),
                }
            }
        }
    }
    groups.sort_by_key(|(sig, _)| *sig);
    groups
        .into_iter()
        .filter_map(|(sig, pts)| {
            let c = pts.iter().fold(Vec3::ZERO, |a, p| a + *p) * (1.0 / pts.len() as f64);
            // The sample nearest the middle (the middle itself may be outside a curved cell).
            let rep = pts.iter().min_by(|a, b| a.dist(c).total_cmp(&b.dist(c))).copied()?;
            let inside: Vec<&str> = bodies.iter().enumerate().filter(|(t, _)| sig & (1 << t) != 0).map(|(_, (name, _))| name.as_str()).collect();
            Some((rep, format!("Inside {}", inside.join(", "))))
        })
        .collect()
}

/// What Boundary Fill's Tools take: bodies, upstream features, and planes that close them.
const FILL_TOOLS: selection::Accept = BODIES | PLANES | selection::FEATURES;

/// An input that takes bodies and nothing else a pick could be but a body's face, edge, vertex or
/// component, which stand for their body there. Boundary Fill's Tools also take planes, and keep
/// that.
fn takes_only_bodies(i: &SelInput) -> bool {
    i.accept == BODIES || i.accept == selection::BODY_OR_FEATURE || i.accept == FILL_TOOLS
}

/// The origin and construction planes among the Boundary Fill tools, by name, as they lie.
fn fill_planes(s: &Session, tools: &[Sel]) -> Vec<(String, cad_values::Plane)> {
    tools
        .iter()
        .filter_map(|t| match t {
            Sel::Plane { name, feature } => plane_of_pick(s, name, *feature).map(|pl| (name.clone(), pl)),
            _ => None,
        })
        .take(16)
        .collect()
}

/// The planes among the Boundary Fill tools, as the command takes them: a construction plane by
/// its feature id when it was picked (#28984), else by name.
pub(crate) fn fill_plane_names(tools: &[Sel]) -> Vec<String> {
    tools.iter().filter_map(|t| if let Sel::Plane { name, feature } = t { Some(Sel::pick_key(name, *feature)) } else { None }).collect()
}

/// The plane a plane pick stands for, as it lies: the picked construction plane by its feature id
/// when the pick carries one (another feature can share its name, #28984), else by name.
pub(crate) fn plane_of_pick(s: &Session, name: &str, feature: Option<u64>) -> Option<cad_values::Plane> {
    match feature {
        Some(id) => solidcraft_engine::view::construction_planes(s).into_iter().find(|(f, ..)| *f == id).map(|(_, _, pl)| pl),
        None => plane_by_name(s, name),
    }
}

/// The point a construction point pick stands for: the picked feature's by its id when the pick
/// carries one (#28984), else by name.
fn point_of_pick(s: &Session, name: &str, feature: Option<u64>) -> Option<Vec3> {
    let Some(id) = feature else { return point_by_name(s, name) };
    crate::open_meshing::session_world(s).construct.iter().find(|c| c.feature == id).and_then(|c| match &c.geom {
        solidcraft_engine::doc::construct::ConstructGeom::Point(p) => Some(*p),
        _ => None,
    })
}

/// Which tools hold a point (the low bits) and which side of each plane it is on (from bit 16).
fn fill_signature(indexes: &[solidcraft_engine::geom::InsideIndex<'_>], planes: &[(String, cad_values::Plane)], p: Vec3) -> u32 {
    let held = indexes.iter().enumerate().fold(0u32, |acc, (t, ix)| if ix.contains(p) { acc | (1 << t) } else { acc });
    planes.iter().enumerate().fold(held, |acc, (t, (_, pl))| if pl.height(p) > 0.0 { acc | (1 << (16 + t)) } else { acc })
}

/// The label of the found cell each stored point lies in: the cell with the point's own signature
/// (the tools that hold it and its side of each plane), the nearest of those to the point. A point
/// in no found cell takes the nearest cell.
pub(crate) fn fill_cells_holding(
    st: &solidcraft_engine::doc::ModelState,
    tools: &[String],
    planes: &[(String, cad_values::Plane)],
    stored: &[Vec3],
    found: &[(Vec3, String)],
) -> Vec<String> {
    let bodies: Vec<_> = tools.iter().filter_map(|n| st.body(n).map(|b| b.mesh())).take(16).collect();
    let indexes: Vec<_> = bodies.iter().map(|m| m.inside_index()).collect();
    let reps: Vec<u32> = found.iter().map(|(p, _)| fill_signature(&indexes, planes, *p)).collect();
    stored
        .iter()
        .filter_map(|c| {
            let sig = fill_signature(&indexes, planes, *c);
            let nearest = |same: bool| {
                found
                    .iter()
                    .zip(&reps)
                    .filter(|(_, r)| !same || **r == sig)
                    .min_by(|a, b| a.0.0.dist(*c).total_cmp(&b.0.0.dist(*c)))
                    .map(|(x, _)| x.1.clone())
            };
            nearest(true).or_else(|| nearest(false))
        })
        .collect()
}

/// [`fill_cells`] with plane tools: a plane cuts space like an infinite plane, so the cells are the
/// connected regions of one signature (the tools that hold a point and its side of each plane).
/// A region outside every tool is a cell only when it does not reach the edge of the sampled box
/// (the tools and planes close it off).
fn fill_cells_between(
    names: &[&str],
    indexes: &[solidcraft_engine::geom::InsideIndex<'_>],
    bb: &Aabb3,
    planes: &[(String, cad_values::Plane)],
    n: usize,
) -> Vec<(Vec3, String)> {
    let at = |i: usize, lo: f64, hi: f64| lo + (hi - lo) * (i as f64 + 0.5) / n as f64;
    let cell_count = n * n * n;
    // The box reaches past the tools, so a cavity a plane closes at the tools' own edge stays inside
    // it, and only a region open to the outside reaches the box's edge.
    let pad = ((bb.max.x - bb.min.x).max(bb.max.y - bb.min.y).max(bb.max.z - bb.min.z) * 0.25).max(1e-3);
    let lo = Vec3::new(bb.min.x - pad, bb.min.y - pad, bb.min.z - pad);
    let hi = Vec3::new(bb.max.x + pad, bb.max.y + pad, bb.max.z + pad);
    let point = |c: usize| Vec3::new(at(c / (n * n), lo.x, hi.x), at(c / n % n, lo.y, hi.y), at(c % n, lo.z, hi.z));
    // Which tools hold a point (the low bits) and which side of each plane it is on (from bit 16).
    let signature = |p: Vec3| fill_signature(indexes, planes, p);
    let sigs: Vec<u32> = (0..cell_count).map(|c| signature(point(c))).collect();
    let mut seen = vec![false; cell_count];
    let mut out: Vec<(Vec3, String)> = Vec::new();
    let mut labels: Vec<String> = Vec::new();
    for start in 0..cell_count {
        if seen.get(start).copied().unwrap_or(true) {
            continue;
        }
        let sig = sigs.get(start).copied().unwrap_or(0);
        let mut stack = vec![start];
        let mut members: Vec<usize> = Vec::new();
        let mut reaches_edge = false;
        if let Some(s) = seen.get_mut(start) {
            *s = true;
        }
        while let Some(c) = stack.pop() {
            members.push(c);
            let (i, j, k) = (c / (n * n), c / n % n, c % n);
            reaches_edge |= [i, j, k].iter().any(|&x| x == 0 || x + 1 == n);
            let mut neighbours: Vec<usize> = Vec::new();
            if i > 0 {
                neighbours.push(c - n * n);
            }
            if i + 1 < n {
                neighbours.push(c + n * n);
            }
            if j > 0 {
                neighbours.push(c - n);
            }
            if j + 1 < n {
                neighbours.push(c + n);
            }
            if k > 0 {
                neighbours.push(c - 1);
            }
            if k + 1 < n {
                neighbours.push(c + 1);
            }
            for nb in neighbours {
                if sigs.get(nb) == Some(&sig) && seen.get(nb) == Some(&false) {
                    if let Some(s) = seen.get_mut(nb) {
                        *s = true;
                    }
                    stack.push(nb);
                }
            }
        }
        let held = sig & 0xffff;
        // Outside every tool and open to the edge of the box: not enclosed.
        if held == 0 && reaches_edge {
            continue;
        }
        let pts: Vec<Vec3> = members.iter().map(|&c| point(c)).collect();
        let centre = pts.iter().fold(Vec3::ZERO, |a, p| a + *p) * (1.0 / pts.len().max(1) as f64);
        let Some(rep) = pts.iter().min_by(|a, b| a.dist(centre).total_cmp(&b.dist(centre))).copied() else { continue };
        let inside: Vec<&str> = names.iter().enumerate().filter(|(t, _)| held & (1 << t) != 0).map(|(_, name)| *name).collect();
        let base = if inside.is_empty() { "Enclosed by the tools and planes".to_string() } else { format!("Inside {}", inside.join(", ")) };
        let sides: Vec<String> = planes
            .iter()
            .enumerate()
            .map(|(t, (name, _))| format!("{} {name}", if sig & (1 << (16 + t)) != 0 { "above" } else { "below" }))
            .collect();
        let mut label = format!("{base}, {}", sides.join(", "));
        // A region apart from another of the same signature gets its own number.
        let same = labels.iter().filter(|l| **l == label).count();
        labels.push(label.clone());
        if same > 0 {
            label = format!("{label} #{}", same + 1);
        }
        out.push((rep, label));
        if out.len() >= 64 {
            break;
        }
    }
    out
}

/// The most picks Measure keeps with its spacing option on: what `inspect.measure` takes.
const MEASURE_SPACING_ITEMS: usize = 64;

/// Measure again when the picked items or the design changed (a parameter edited, undo, a script
/// or an agent), as the quick readout does: the panel never shows the design as it was.
fn update_measure(app: &SolveApp, d: &mut Dialog) {
    let items: Vec<Sel> = sels(d, 0).to_vec();
    let now = Some(measured_design(&app.session));
    if let Kind::Measure { result, of, at, labels, .. } = &mut d.kind
        && (*of != items || *at != now)
    {
        // Another measurement: its labels start in their own places.
        if *of != items {
            *labels = Default::default();
        }
        *result = if items.is_empty() { None } else { Some(app.session.measure_items(&items)) };
        *of = items;
        *at = now;
    }
}

/// Which distance of a pair the Measure panel shows (and the canvas draws).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    /// Centre to centre, or from a round item's axis.
    Centre,
    /// Closest points.
    Min,
    /// Farthest points.
    Max,
}

/// A finite `[x, y, z]` of plain numbers.
pub(crate) fn vec3_of(v: &Value) -> Option<Vec3> {
    let a = v.as_array()?;
    let p = Vec3::new(a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?);
    p.is_finite().then_some(p)
}

/// The distance shown for a measured pair: which one, its value and its two ends. The chosen
/// one when the result has it, otherwise the result's default (centre, else the closest).
pub(crate) fn shown_distance(r: &Value, show: Option<Shown>) -> Option<(Shown, f64, Vec3, Vec3)> {
    let get = |which: Shown| -> Option<(Shown, f64, Vec3, Vec3)> {
        let (d, from, to) = match which {
            Shown::Centre => ("center_distance", "center_from", "center_to"),
            Shown::Min => ("distance_mm", "from", "to"),
            Shown::Max => ("max", "max_from", "max_to"),
        };
        Some((which, r.get(d)?.as_f64()?, vec3_of(r.get(from)?)?, vec3_of(r.get(to)?)?))
    };
    let default = if r.get("measure").and_then(Value::as_str) == Some("center") { Shown::Centre } else { Shown::Min };
    show.and_then(get).or_else(|| get(default)).or_else(|| get(Shown::Min))
}

/// A new To Object target of a new extrude sets the distance to how far it is, so the length
/// shows and stays when the extent goes back to Distance.
fn sync_reach(app: &SolveApp, d: &mut Dialog) {
    let Kind::Extrude { smart, start, to_offset, .. } = &d.kind else { return };
    if !smart.auto_to_object {
        return;
    }
    let target = d.inputs.iter().find(|i| i.label == TO_OBJECT).and_then(|i| i.items.first()).cloned();
    if smart.target == target {
        return;
    }
    // A start offset, a To offset or a From Object move the ends: the distance stays as it is.
    let plain = d.editing.is_none() && start.trim().is_empty() && to_offset.trim().is_empty() && !object_on(&d.inputs, FROM_OBJECT);
    // Picks and the profiles' plane are both in world space.
    let profiles = || d.inputs.first().and_then(|i| i.items.first()).and_then(|first| profile_plane(&app.session, first));
    let reach = match &target {
        Some(Sel::Face { point, .. } | Sel::Vertex { point, .. }) if plain => profiles().map(|plane| plane.height(*point)),
        Some(Sel::ConstructionPoint { name, feature }) if plain => {
            profiles().zip(point_of_pick(&app.session, name, *feature)).map(|(plane, point)| plane.height(point))
        }
        Some(Sel::ExternalSketchPoint { sketch, id }) if plain => {
            profiles().zip(sketch_point_of_pick(&app.session, *sketch, id)).map(|(plane, point)| plane.height(point))
        }
        // Where the plane meets the line along the extrusion through the profiles' origin.
        Some(Sel::Plane { name, feature }) if plain => profiles()
            .zip(plane_of_pick(&app.session, name, *feature))
            .and_then(|(plane, to)| solidcraft_engine::doc::kernel::level_on_plane(&plane, plane.origin, &to).ok()),
        _ => None,
    };
    let Kind::Extrude { smart, distance, direction, .. } = &mut d.kind else { return };
    smart.target = target;
    if let Some(reach) = reach.filter(|r| r.is_finite() && r.abs() > 1e-9) {
        let text = format!("{:.6}", reach.abs());
        *distance = format!("{} mm", text.trim_end_matches('0').trim_end_matches('.'));
        // The side the target is on, for when the extent goes back to Distance.
        if *direction < 2 {
            *direction = usize::from(reach < 0.0);
        }
    }
}

/// Smart Extrude (#1257, see [`crate::smart_extrude`]): a new pick sets the direction from the
/// side it was picked from, and the automatic operation follows the geometry, latched per side.
fn auto_operation(app: &SolveApp, d: &mut Dialog) {
    let Kind::Extrude { smart, .. } = &d.kind else { return };
    let picked = d.inputs.first().map(|i| i.items.as_slice()).unwrap_or_default();
    if smart.picked != picked {
        let new_first = smart.picked.first() != picked.first();
        let picked = picked.to_vec();
        let side_of_pick = if new_first && !smart.manual_dir { picked.first().and_then(|first| picked_side(app, d, first)) } else { None };
        let Kind::Extrude { direction, smart, .. } = &mut d.kind else { return };
        smart.picked = picked;
        smart.latch = None;
        if *direction < 2
            && let Some(dir) = side_of_pick
        {
            *direction = dir;
        }
    }
    point_cut_into_body(app, d);
    let Kind::Extrude { direction, distance, .. } = &d.kind else { return };
    let Ok(dist) = crate::length_input::eval(&app.session.doc, distance, ValueKind::Length) else { return };
    let mut side = crate::smart_extrude::side(dist, *direction);
    if !matches!(d.kind, Kind::Extrude { auto_op: true, .. }) {
        return;
    }
    let Some(params) = dialog_commands(app, d).ok().and_then(|c| c.into_iter().next()).map(|(_, p)| p) else { return };
    // A new start (From Object, a start offset) puts the extrude somewhere else: the latch was
    // decided for the old one (#467).
    let start = json!([params.get("from"), params.get("start_offset")]);
    if let Kind::Extrude { smart, .. } = &mut d.kind
        && smart.start != start
    {
        smart.start = start;
        smart.latch = None;
    }
    // Showing or hiding a body changes what the extrude meets: the latch was decided among the
    // bodies shown before (#9919).
    let shown = solidcraft_engine::shown_scope(&app.session);
    if let Kind::Extrude { smart, .. } = &mut d.kind
        && smart.shown != shown
    {
        smart.shown = shown.clone();
        smart.latch = None;
    }
    // To an object, the extrude goes to it on whichever side it is: that is the side (#1633).
    if params.get("to").is_some()
        && let Some(reach) = solidcraft_engine::extrude_reach(&app.session, &params)
    {
        side = crate::smart_extrude::side(reach, 0);
    }
    // Hidden bodies are out of its scope (#6901). With none shown there is nothing to join or
    // cut: an empty `participants` would read as every body, hidden ones too (#9919).
    let mut params = params;
    let mut nothing_shown = false;
    // Target Bodies' All (an empty `participants`) takes hidden bodies too once made; the choice
    // still goes by what is shown.
    if let Some(shown) = shown
        && params.get("participants").and_then(Value::as_array).is_none_or(Vec::is_empty)
    {
        nothing_shown = shown.is_empty();
        params["participants"] = json!(shown);
    }
    // A model that cannot be placed suggests nothing; running the command reports why.
    let fresh = if nothing_shown {
        Some("new")
    } else {
        // Asked again only when the parameters or the design change: it casts rays through
        // every triangle of the bodies, milliseconds a frame on a large part.
        let key = auto_operation_key(app, &params);
        let cached = match &d.kind {
            Kind::Extrude { smart, .. } => smart.auto.filter(|(k, _)| *k == key).map(|(_, op)| op),
            _ => None,
        };
        match cached {
            Some(op) => op,
            None => {
                #[cfg(test)]
                AUTO_OPERATION_ASKED.with(|n| n.set(n.get() + 1));
                let op = solidcraft_engine::auto_operation(&app.session, &params).ok().flatten();
                if let Kind::Extrude { smart, .. } = &mut d.kind {
                    smart.auto = Some((key, op));
                }
                op
            }
        }
    };
    let Some(fresh) = fresh.and_then(|op| OPS.iter().position(|o| *o == op)) else {
        return;
    };
    if let Kind::Extrude { operation, smart, .. } = &mut d.kind {
        *operation = crate::smart_extrude::operation(fresh, *operation, side, &mut smart.latch);
    }
}

/// Cut chosen by hand on a one-sided extrude that points away from the body turns to point into
/// it (#18243). Asked once, when Cut is chosen; a direction set by hand is never changed.
fn point_cut_into_body(app: &SolveApp, d: &mut Dialog) {
    let Kind::Extrude { smart, direction, .. } = &mut d.kind else { return };
    if !std::mem::take(&mut smart.point_cut) || smart.manual_dir || *direction > 1 {
        return;
    }
    let cuts = |d: &Dialog| {
        let params = dialog_commands(app, d).ok().and_then(|c| c.into_iter().next()).map(|(_, p)| p)?;
        solidcraft_engine::auto_operation(&app.session, &params).ok().flatten()
    };
    if cuts(d) == Some("cut") {
        return;
    }
    let mut flipped = d.clone();
    if let Kind::Extrude { direction, .. } = &mut flipped.kind {
        *direction = 1 - *direction;
    }
    if cuts(&flipped) == Some("cut")
        && let Kind::Extrude { direction, .. } = &mut d.kind
    {
        *direction = 1 - *direction;
    }
}

/// What [`solidcraft_engine::auto_operation`] depends on besides its parameters: the design
/// (its revision counts every change, shown bodies too), which design it is, and the active
/// component the extrude goes into.
fn auto_operation_key(app: &SolveApp, params: &Value) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    params.to_string().hash(&mut h);
    app.session.revision.hash(&mut h);
    app.session.document_id.hash(&mut h);
    app.session.active_component.hash(&mut h);
    app.session.active_occurrence_path.hash(&mut h);
    h.finish()
}

#[cfg(test)]
thread_local! {
    static AUTO_OPERATION_ASKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How often the extrude window asked the engine for its automatic operation on this thread.
#[cfg(test)]
pub(crate) fn auto_operation_asked() -> usize {
    AUTO_OPERATION_ASKED.with(std::cell::Cell::get)
}

/// The one-side direction a new extrude takes for its first pick: toward the side of a sketch
/// profile (or curve) the camera looks from; None for picks that keep their own way.
fn picked_side(app: &SolveApp, d: &Dialog, first: &Sel) -> Option<usize> {
    let normal = match first {
        Sel::Profile { sketch, .. } => crate::canvas::profile_plane(app, *sketch)?.normal(),
        Sel::SketchCurve { .. } => {
            crate::open_meshing::session_world(&app.session).sketch(picks_sketch(app, std::slice::from_ref(first), None)?)?.plane.normal()
        }
        Sel::Face { .. } => return Some(0),
        _ => return None,
    };
    let (at, _) = crate::canvas::anchor(app, d)?;
    Some(crate::smart_extrude::picked_direction(crate::smart_extrude::view_ray(&app.cam, at), normal, false))
}

/// Discard an editor whose target was removed, before its preview can draw again. Show the sketch
/// of the Extrude, Revolve, sheet metal base, contour flange or tab, or Hole at sketch
/// points the open dialog edits, or the sketch an Extrude or Revolve ended on its way to opening
/// (#14128) or took its first profile from (#27727), and only while it is open: whichever way
/// the dialog closed (OK, Cancel, another tool, another design), the sketch returns to its own
/// visibility.
pub(crate) fn sync_feature_edit(app: &mut SolveApp) {
    if app.dialog.as_ref().and_then(|d| d.editing).is_some_and(|(id, _)| app.session.doc.feature(id).is_none()) {
        // Undo or deletion already chose the current document and history. Cancel's rollback
        // would try to restore the obsolete editing session; just discard its work instead.
        app.dialog = None;
        app.applying = None;
        if let Some(state) = app.editing_state.take() {
            // Undo can save the editor's temporary rollback in Redo (deletion saves it in
            // Undo). Those exact snapshots belong to the complete design, with its old marker.
            for snapshot in app.session.undo.iter_mut().chain(&mut app.session.redo) {
                if std::sync::Arc::ptr_eq(&snapshot.doc, &state.source.doc) {
                    snapshot.doc = state.original.doc.clone();
                }
            }
        }
        app.preview.reset();
        app.op_check.abandon();
    }
    let edited = app.dialog.as_ref().and_then(|d| d.editing).and_then(|(id, _)| match &app.session.doc.feature(id)?.kind {
        FeatureKind::Extrude { sketch, .. }
        | FeatureKind::Revolve { sketch, .. }
        | FeatureKind::SheetBase { sketch, .. }
        | FeatureKind::SheetContour { sketch, .. }
        | FeatureKind::SheetTab { sketch, .. }
        | FeatureKind::Hole { points: Some(solidcraft_engine::doc::SketchPoints { sketch, single: false, .. }), .. } => Some(**sketch),
        _ => None,
    });
    // A new Extrude or Revolve remembers the sketch of the first profile picked in it (#27727).
    if let Some(d) = app
        .dialog
        .as_mut()
        .filter(|d| d.editing.is_none() && d.picked_from_sketch.is_none() && matches!(d.kind, Kind::Extrude { .. } | Kind::Revolve { .. }))
    {
        d.picked_from_sketch =
            d.inputs.first().and_then(|i| i.items.iter().find_map(|x| if let Sel::Profile { sketch, .. } = x { Some(*sketch) } else { None }));
    }
    let started_from = app.dialog.as_ref().and_then(|d| d.started_from_sketch).filter(|&id| app.session.doc.feature(id).is_some());
    // The eye still hides a sketch the dialog only picked from.
    let picked_from = app
        .dialog
        .as_ref()
        .and_then(|d| d.picked_from_sketch)
        .filter(|id| app.session.doc.feature(*id).is_some() && !app.session.visibility.hidden_sketches.contains(id));
    app.session.feature_edit_sketch = edited.or(started_from).or(picked_from);
}

/// Where the Configurations card's dragged width and body height are kept.
const CONFIGURATIONS_SIZE: crate::card_resize::CardSize =
    crate::card_resize::CardSize { width: "sc_configurations_width", height: "sc_configurations_height", handle: "config" };

/// The width a dialog's card asks for: the managers' wider form, a study's table, Frame Member's
/// corner rows, Equation Curve's formulas, or a card.
pub(crate) fn card_width(d: &Dialog) -> f32 {
    let t = Tokens::get();
    if matches!(d.kind, Kind::Appearance(_) | Kind::Material { .. }) {
        t.form_card_width + t.form_label_width + t.space_6
    } else if matches!(d.kind, Kind::StepExport { .. }) {
        // The entire translated face-name option shares one row with its checkbox.
        t.form_card_width + t.form_label_width + 2.0 * t.space_24
    } else if matches!(&d.kind, Kind::Motion(k) if k.shows_table()) {
        t.form_card_width * 3.0
    } else if matches!(d.kind, Kind::Weld(_)) {
        t.form_card_width + 2.0 * (t.space_24 + t.space_16)
    } else if matches!(d.kind, Kind::Measure { dual_units: true, .. }) {
        // Room for the second unit column beside Name, Value and Copy.
        t.form_card_width + 2.0 * (t.space_24 + t.space_16)
    } else if matches!(d.kind, Kind::Frame(_)) {
        // Room for a corner override's type, Flip and bin on one row.
        t.form_card_width + 2.0 * t.space_24
    } else if matches!(d.kind, Kind::ShaftSpline(_)) {
        // Room for a chamfer's type ("Distance and Angle") beside the dialog's long labels.
        t.form_card_width + 2.0 * t.space_24
    } else if matches!(d.kind, Kind::SketchModify(crate::sketch_modify_ui::Mod::Equation { .. })) {
        // Room to read a formula with a few parameter names in it (#32977): a card showed
        // about its first 15 characters.
        t.form_card_width * 2.0
    } else {
        t.form_card_width
    }
}

/// A dialog's primary and closing actions. Measure only closes; a deletion's primary action
/// says what it does.
pub(crate) fn action_labels(kind: &Kind) -> (&'static str, &'static str) {
    match kind {
        Kind::Measure { .. } => ("", "ui.close"),
        Kind::ConfirmDelete { .. } => ("Delete", "Cancel"),
        Kind::SaveMesh(k) => (crate::dialogs_save_mesh::button(k), "Cancel"),
        Kind::UrdfExport(_) => ("Export URDF…", "Cancel"),
        Kind::SdfExport(_) => ("Export SDF Model…", "Cancel"),
        Kind::StepExport { .. } => ("Export STEP…", "Cancel"),
        Kind::Package(_) => ("package.button", "Cancel"),
        Kind::ViewDxf { .. } | Kind::Sheet(crate::dialogs_sheet::Sm::ExportDxf { .. }) => ("Export DXF…", "Cancel"),
        // A new section is kept by Save or thrown away by Done; a section opened again is
        // changed by Save or left as it was by Cancel.
        Kind::Section { add: true, .. } => ("Save", "Done"),
        Kind::Section { .. } => ("Save", "Cancel"),
        _ => ("OK", "Cancel"),
    }
}

/// The key a tool dialog's place beside the navigation bar is kept under in `dialog_dock`: its
/// command (`solid.extrude`), else its title.
fn bar_dock_key(d: &Dialog) -> &'static str {
    if press_pull_extrude(d) { "solid.press_pull" } else { d.command().unwrap_or(title_of(d)) }
}

/// A tool dialog docked beside the navigation bar ([`bar_docked`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct BarDocked {
    /// Its anchor, the card's top-right corner.
    pub(crate) at: egui::Pos2,
    /// The size it had when last drawn (the guess before it ever was), which it is placed from.
    drawn: egui::Vec2,
    /// What it wanted beyond that ([`Panel::wanted_height`](crate::ui_kit::Panel::wanted_height)).
    wanted: f32,
    window: egui::Id,
    /// The room the card is held to: beside a bar at the bottom of the view it ends level with the
    /// bar, and a form too tall for the room above scrolls.
    pub(crate) room: egui::Rect,
}

/// Where the tool `key`'s dialog sits docked beside the navigation bar; None: not docked, or
/// there is no bar or no room in `bounds`.
pub(crate) fn bar_docked(
    app: &SolveApp,
    ctx: &egui::Context,
    key: &str,
    window: egui::Id,
    bounds: egui::Rect,
    guess: egui::Vec2,
) -> Option<BarDocked> {
    let side = app.preferences.dialog_dock.get(key).and_then(|s| crate::canvas::BarDock::from_pref(s))?;
    let bar = crate::canvas::nav_bar_in(ctx, bounds)?;
    let drawn = ctx.memory(|m| m.area_rect(window)).map_or(guess, |r| r.size());
    // Placed for its whole height: a card held short by the room below its top would stay short.
    let wanted = crate::ui_kit::Panel::wanted_height(ctx, window);
    let r = crate::canvas::dialog_by_bar(bar, bounds, side, drawn + egui::vec2(0.0, wanted))?;
    // The card keeps its surface's gap from the bottom of its room.
    let gap = crate::ui_kit::Container::new(ctx, crate::ui_kit::Surface::Feature).gap();
    let room =
        if bar.center().y < bounds.center().y { bounds } else { egui::Rect::from_min_max(bounds.min, egui::pos2(bounds.right(), r.bottom() + gap)) };
    Some(BarDocked { at: egui::pos2(r.right(), r.top().max(bounds.top())), drawn, wanted, window, room })
}

/// After a dialog docked beside the bar is drawn at `rect`: placed for another size (it grew or
/// shrank, or opened for the first time, or its body now wants more room than it has), it is
/// drawn again this frame at its new size, so its edge never leaves the bar's for a frame.
pub(crate) fn settle_bar_docked(ctx: &egui::Context, placed: Option<BarDocked>, moved: egui::Vec2, rect: Option<egui::Rect>) {
    if let (Some(placed), Some(rect)) = (placed, rect)
        && moved == egui::Vec2::ZERO
        && ((rect.size() - placed.drawn).abs().max_elem() > 0.5
            || (crate::ui_kit::Panel::wanted_height(ctx, placed.window) - placed.wanted).abs() > 0.5)
    {
        ctx.request_discard("docked dialog resized");
        ctx.request_repaint();
    }
}

/// A tool dialog dropped by its title at `dropped`: beside the navigation bar it docks there for
/// its tool `key`, and opens there next time; dropped away from it, it floats where it was dropped
/// and the next opens at the view's edge. With the bar hidden a drop keeps the docked side.
/// `offset`: its drag offset now; `shift`: how far its docked place was from the view's edge.
pub(crate) fn bar_drop(
    app: &mut SolveApp,
    ctx: &egui::Context,
    (key, drag_key): (&str, &str),
    bounds: egui::Rect,
    dropped: egui::Rect,
    offset: egui::Vec2,
    shift: egui::Vec2,
) {
    let Some(bar) = crate::canvas::nav_bar_in(ctx, bounds) else { return };
    // The dialog moves to its new place on the next frame, with no input to wake it.
    ctx.request_repaint();
    match crate::canvas::BarDock::beside(bar, dropped, crate::canvas::DIALOG_DOCK_SNAP) {
        Some(side) => {
            app.preferences.dialog_dock.insert(key.to_owned(), crate::canvas::BarDock::pref(Some(side)).to_owned());
            crate::frame::set_dock_offset(ctx, drag_key, egui::Vec2::ZERO);
        }
        None if app.preferences.dialog_dock.remove(key).is_some() => crate::frame::set_dock_offset(ctx, drag_key, offset + shift),
        None => {}
    }
}

/// Whether OK and Cancel in the view's corner act on the dialog (#6709): every docked dialog;
/// a deletion asks in a modal card of its own, which the corner must not answer.
pub(crate) fn corner_confirms(d: &Dialog) -> bool {
    // A plugin's picks are confirmed by Run in its own window.
    !matches!(d.kind, Kind::ConfirmDelete { .. } | Kind::PluginPick { .. })
}

/// Endplate Connector and Frame Member start at the top of the view and take its full height:
/// the axis view and the view's controls move left of them ([`crate::shell::navigator_clears`]).
/// Every other dialog starts below the axis view and covers the controls it is dragged over.
pub(crate) fn takes_full_height(kind: &Kind) -> bool {
    matches!(kind, Kind::EndPlate(_) | Kind::Frame(_))
}

/// Show the active dialog (if any), docked flush to an edge of the viewport just below the axis
/// view, sized to its content. The right edge is its place, except while a sketch is open: the
/// Sketch Palette keeps the right there, and the dialog takes the left so both stay on screen.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    // The Custom Opacity card is drawn after this dialog and owns the keyboard while it is open.
    let opacity_card = crate::opacity_menu::asking(app);
    let escape_routed_here =
        !opacity_card && (!crate::viewport_status::enabled(app) || app.escape_owner.is_none_or(|owner| owner == crate::EscapeOwner::Dialog));
    // Editors can consume Escape while dropping focus. Keep the press for the command's
    // late cancellation handler; escape_routed_here still gives overlays first refusal.
    let escape_pressed = ctx.input(|i| i.key_pressed(egui::Key::Escape)) && !egui::Popup::is_any_open(ctx) && !crate::ui_kit::Menu::any_open(ctx);
    // A click in the view's corner is for the dialog open this frame, or for none.
    let corner = app.viewport.corner.take();
    app.viewport.corner_ok = false;
    sync_feature_edit(app);
    app.op_check.poll();
    crate::command_sketch::tick(app);
    // Where last frame's dialog stood, which this frame's view controls were placed around.
    let placed_around = app.viewport.dialog_rect;
    if app.tree.redefine.is_none() {
        app.viewport.dialog_rect = None;
    }
    let Some(d) = app.dialog.take() else {
        // The window a check was for closed: it stops (#6901).
        app.op_check.abandon();
        return;
    };
    // The plugin's tool window owns the form and actions. This dialog only routes viewport picks.
    if matches!(d.kind, Kind::PluginPick { .. }) {
        // Escape stops picking at once; the plugin's window closes on it too, as a tool's does.
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && !app.esc_handled && escape_routed_here {
            app.esc_handled = true;
            crate::plugin_menu::stop_picking(app, d);
        } else {
            app.dialog = Some(d);
        }
        return;
    }
    // The T-spline cage editor shows no card: it works on the canvas and its menu, and closes
    // with its feature.
    let Some(d) = crate::tspline_edit::frame(app, ctx, d, escape_pressed && !app.esc_handled && escape_routed_here, corner) else {
        return;
    };
    let mut d = d;
    // Edit Text lasts as long as its text: other design changes leave it open.
    if let Kind::Text(k) = &mut d.kind
        && !crate::sketch_text::refresh(app, k)
    {
        return;
    }
    crate::sketch_text::sync_path(&mut d);
    auto::sync(app, &mut d);
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    if let Kind::TextMove(k) = &d.kind
        && !crate::sketch_text_move::valid(app, k)
    {
        return;
    }
    sync_reach(app, &mut d);
    auto_operation(app, &mut d);
    // Target Bodies as they stand for the operation before it is chosen, so the check below runs
    // the inputs OK sends: a box the window's first pass adds after it would change the check's
    // inputs on its next pass (a first frame run again, #32529), setting that check aside.
    targets::sync(&app.session, &mut d);
    crate::op_auto::update(app, &mut d);
    // A check running beside the window, or waiting for its inputs to stand still, is taken in
    // (and started) on a later frame.
    if app.op_check.busy() {
        ctx.request_repaint_after(std::time::Duration::from_millis(30));
    }
    // After the operation is chosen: Target Bodies come and go with it in the same frame, so the
    // rows below (OK among them) don't move a frame later, under a click aimed at them.
    targets::sync(&app.session, &mut d);
    d.sync_thread(&app.session);
    d.sync_material(&app.session);
    update_measure(app, &mut d);
    update_fill_cells(app, &mut d);
    // A refused OK's error is about the inputs it ran with (#641). Once a value (in the dialog,
    // or on the canvas, which the viewport applied earlier this frame), a pick or the design (a
    // parameter the inputs use) changes, it gives way to what the inputs make now: their own
    // error, or nothing and the live preview. `built`: whether they make commands, for OK below.
    let mut built = None;
    if d.error.is_some()
        && let Some(was) = &d.refused
    {
        let now = Refused::now(app, &d);
        built = Some(now.commands.is_ok());
        if now != *was {
            d.error = now.commands.as_ref().err().cloned();
            d.refused = d.error.is_some().then_some(now);
        }
    }
    let t = Tokens::get();
    let vp = crate::agent_chat::tool_space(app, crate::shell::content_rect(app, app.viewport.rect.unwrap_or_else(|| ctx.content_rect())));
    let placement = crate::shell::editor_space(app, vp);
    let side = crate::frame::Side::Right;
    let window_id = egui::Id::unique(("sc_dialog", title_of(&d)));
    // In a small window, a card that would take more than half of the view's width goes along
    // the view's bottom instead, as wide as the view and at most half as tall: it stands on the
    // bottom with the height it took last frame with its whole body shown, its top never above
    // the view's middle, and its body scrolls past that. Before its first frame it has the whole
    // lower half, so its first measure is of its contents and not of the room it was given.
    let along_bottom = crate::small_window::card_at_bottom(ctx.content_rect().width(), placement.width(), card_width(&d));
    let full_height = crate::ui_kit::Panel::last_full_height(ctx, window_id);
    let gap = crate::ui_kit::Container::for_layout(app.ui.layout, crate::ui_kit::Surface::Feature).gap();
    let top = if along_bottom {
        crate::small_window::card_top(placement, gap, full_height)
    } else if takes_full_height(&d.kind) {
        crate::shell::content_rect(app, placement).top()
    } else {
        crate::shell::panel_top(app, placement, placement.bottom(), side)
    };
    // Empty/hostile viewport geometry cannot provide a safe window rectangle.
    if !vp.is_finite() || !vp.is_positive() {
        app.dialog = Some(d);
        return;
    }
    let drag_key = side.dialog_offset_key();
    let moved = crate::frame::dock_offset_of(ctx, drag_key, d.opened);
    let drag_bounds = crate::shell::tool_drag_rect(app, vp);
    // Endplate Connector's dialog ends above History (the shared bounds let a tool sheet cover it).
    let drag_bounds = if matches!(d.kind, Kind::EndPlate(_)) { crate::shell::bottom_readout_rect(app, drag_bounds) } else { drag_bounds };
    // In a window too low for the card to show a field between its header and OK, it starts higher.
    let low = ctx.content_rect().height() < crate::small_window::FULL_LAYOUT.y;
    let roof = ctx.content_rect().top() + crate::app_bar::HEIGHT;
    let raised = low.then(|| {
        // The card ends above a history docked under it, as `height_bottom` below holds it.
        let right = side.anchor_x(placement);
        let left = if along_bottom { placement.left() } else { right - card_width(&d) };
        let view = crate::shell::bottom_readout_under(app, drag_bounds, egui::Rangef::new(left, right));
        crate::small_window::raised_top(top, view, roof, gap, full_height)
    });
    let raised = raised.filter(|raised| *raised < top.max(drag_bounds.top()));
    let edge = egui::pos2(side.anchor_x(placement), raised.unwrap_or(top));
    let drag_bounds = raised.map_or(drag_bounds, |top| drag_bounds.with_min_y(drag_bounds.top().min(top)));
    let dock_key = bar_dock_key(&d);
    // A card along the bottom, or a raised one, docks beside the navigation bar again only once
    // the window is large enough, and it does not follow a drag.
    let placed_low = along_bottom || raised.is_some();
    let by_bar = if placed_low { None } else { bar_docked(app, ctx, dock_key, window_id, drag_bounds, egui::vec2(card_width(&d), 300.0)) };
    let docked = by_bar.map_or(edge, |b| b.at);
    // Held level with the bar while it sits there; dragged, it moves as any dialog does.
    let card_room = by_bar.filter(|_| moved == egui::Vec2::ZERO).map_or(drag_bounds, |b| b.room);
    let anchor = if placed_low { edge } else { crate::frame::offset_anchor(docked, moved, drag_bounds, side) };
    let mut keep = true;
    let mut ok = false;
    let mut applied = false;
    let mut apply_again = app.applying.is_some() && d.repeat_after_apply;
    let mut adopted = false;
    let mut cancel = false;
    let mut enter = false;
    let mut value_fields = Vec::new();

    let raw_title = title_of(&d);
    let translated_title = tr(raw_title);
    let heading = if d.editing.is_some() { tr!("dialog.edit_title", title = translated_title) } else { translated_title.to_string() };
    let frame = crate::ui_kit::Panel::feature_frame(ctx, app.ui.layout, side);
    // OK is offered once the inputs make a feature.
    let has_ok = !matches!(d.kind, Kind::Sketch | Kind::Measure { .. });
    let valid = match &d.kind {
        Kind::Sketch => false,
        // Nothing picked is an answer too: OK adds no pill.
        Kind::ChatContext => true,
        Kind::ScaleInk { .. } | Kind::EditInk(_) => apply_commands(app, &d).is_ok(),
        Kind::Material { editor, .. } => !editor.editing() && apply_commands(app, &d).is_ok(),
        Kind::SaveMesh(k) => crate::dialogs_save_mesh::ready_for(k, &d.inputs),
        Kind::StepExport { .. } => crate::toolbar::FileAction::Export("step").enabled(app),
        Kind::Split { trim: true, .. } => apply_commands(app, &d).is_ok() && app.preview.error.is_none(),
        // OK waits for values the engine takes; the drawing says why it does not.
        Kind::ShaftSpline(_) => built.unwrap_or_else(|| apply_commands(app, &d).is_ok()),
        // A browser worker can refuse a display transfer limit while OK can still build the
        // gear. Helical gears were accepted without a browser preview before this path.
        Kind::Gear(g) if cfg!(target_arch = "wasm32") && g.helix_angle != 0.0 => apply_commands(app, &d).is_ok(),
        // A drawing whose Resolution was just changed is being measured again, and the Simplify
        // distance is still the one fitted at the old resolution: OK waits for the new fit
        // ([`dialogs_insert_drawing::remeasure`]), so it cannot send a distance that does not fit.
        Kind::InsertDrawing(p) => {
            p.dpi == p.measured_dpi && (built.unwrap_or_else(|| apply_commands(app, &d).is_ok()) && app.preview.error.is_none())
        }
        Kind::SketchModify(crate::sketch_modify_ui::Mod::Corner { .. }) => {
            // Corner dialogs: preview errors are visual only; validation errors from
            // `apply_commands` go to `d.error`. OK stays enabled when the preview fails.
            !has_ok || (built.unwrap_or_else(|| apply_commands(app, &d).is_ok()))
        }
        _ => !has_ok || !d.previews() || (built.unwrap_or_else(|| apply_commands(app, &d).is_ok()) && app.preview.error.is_none()),
    };
    let (ok_label, close_label) = action_labels(&d.kind);
    // A window with Apply ends its run with Done, not OK (#6940); windows without Apply keep OK.
    let repeatable = d.editing.is_none() && !d.extra.contains_key("pattern") && repeatable(&d);
    let ok_label = if repeatable && ok_label == "OK" { tr("ui.dialog_done") } else { ok_label };
    // What the footer's OK takes, for the check in the view's corner too (#6709).
    use crate::tool_form::host::{SecondaryAction, ToolActions, ToolHeader, ToolHost};
    let weld = matches!(d.kind, Kind::Weld(_));
    let actions = ToolActions {
        accept: (!ok_label.is_empty()).then_some(ok_label),
        cancel: close_label,
        secondary: (if weld { Some("ui.weld.new_bead") } else { repeatable.then_some("Apply") }).map(SecondaryAction::ApplyAndContinue),
        valid,
        applying: app.applying.is_some(),
    };
    let ok_enabled = actions.can_accept();
    // #10620: the card widens to fit its widest label in the current language. The body
    // publishes the extra it needs under this key each pass; the card applies it next pass,
    // so the label column grows and the control column keeps its design width. Manager cards
    // keep their approved fixed width. Sheet Metal Rules keeps it too while the rule unfolds
    // from its K-factor, so no rule that exists changes its card; it widens only while a 90° row
    // shows, whose "Bend Deduction at 90°" (#6794) needs the room in English too. It stays a
    // manager card either way: its header keeps the collapse arrow.
    let chart_rule = matches!(
        &d.kind,
        Kind::Sheet(crate::dialogs_sheet::Sm::Rules { unfold, .. })
            if crate::dialogs_sheet::UNFOLD_METHODS.get(*unfold).is_some_and(|method| *method != "k_factor")
    );
    let manager = matches!(
        d.kind,
        Kind::Material { .. }
            | Kind::Appearance(_)
            | Kind::Motion(crate::dialogs_motion::Mo::Configurations { .. })
            | Kind::Plastic(crate::dialogs_plastic::Pl::Rules { .. })
            | Kind::Sheet(crate::dialogs_sheet::Sm::Rules { .. })
    );
    let fixed_width = manager && !chart_rule;
    let grow_key = egui::Id::unique(("sc_dialog_label_grow", raw_title));
    let label_grow = ctx.data(|data| data.get_temp::<f32>(grow_key)).unwrap_or(0.0).min((vp.width() - t.space_24 - card_width(&d)).max(0.0));
    let panel = crate::ui_kit::Panel::new(&heading, window_id, anchor, card_room, side, frame);
    let max_width = (edge.x - drag_bounds.left()).max(crate::frame::DIALOG_MIN_W);
    // The configuration table's card is resized by its edges, like the Parameters card (T-693).
    let sized = matches!(d.kind, Kind::Motion(crate::dialogs_motion::Mo::Configurations { .. })).then_some(CONFIGURATIONS_SIZE);
    let body_height = if weld { Some(vp.height()) } else { sized.as_ref().and_then(|size| size.height(ctx)) };
    let panel = panel.body_height(body_height);
    let panel = if along_bottom {
        panel.width((edge.x - placement.left()).max(0.0))
    } else if fixed_width {
        panel.width(sized.as_ref().and_then(|size| size.width(ctx)).unwrap_or_else(|| card_width(&d)).min(max_width))
    } else {
        // Translated footer actions wider than the card widen it too, so they stay in one row (#29323).
        let actions_width = ctx.data(|data| data.get_temp::<f32>(crate::ui_kit::Panel::actions_width_key(grow_key))).unwrap_or(0.0);
        let actions_width = actions_width.min((vp.width() - t.space_24).max(0.0));
        panel.width((card_width(&d) + label_grow).max(actions_width).min(max_width)).grow_label(grow_key)
    };
    let x = panel.bounded_anchor(ctx).x;
    let width = panel.width.min(drag_bounds.width().max(0.0));
    let column = match side {
        crate::frame::Side::Right => egui::Rangef::new(x - width, x),
        crate::frame::Side::Left => egui::Rangef::new(x, x + width),
    };
    // Weld fills the tool height. Docked beside the bar the card keeps the bar's level, which is the
    // room it was given, so History does not shorten it.
    let held_by_bar = by_bar.is_some() && moved == egui::Vec2::ZERO;
    let panel = panel.height_bottom((!weld && !held_by_bar).then(|| crate::shell::bottom_readout_under(app, drag_bounds, column).bottom()));
    let reset_scroll = d.reset_scroll;
    let panel = panel.reset_scroll(
        reset_scroll && matches!(d.kind, Kind::Appearance(_) | Kind::Motion(crate::dialogs_motion::Mo::Configurations { .. }) | Kind::ShaftSpline(_)),
    );
    // A Press Pull's extrude shows the Press Pull command, not Extrude (#11705).
    let spec = if press_pull_extrude(&d) {
        solidcraft_engine_app::find_command("solid.press_pull")
    } else {
        dense::command(&d.kind).and_then(solidcraft_engine::find_command)
    };
    let icon = spec.as_ref().map_or("", |s| s.icon);
    let label = spec.as_ref().map_or(heading.as_str(), |s| tr(s.label));
    let label = if d.editing.is_some() { heading.as_str() } else { label };
    let header = ToolHeader { icon, title: label };
    let host = ToolHost::new(panel, header, actions, drag_key, moved, docked);
    let window = host.panel.window(ctx);
    let mut painted = false;
    let mut resize = crate::card_resize::Resize::None;
    if let Kind::ConfirmDelete { with, fail, .. } = &d.kind {
        let detail = with.join(" · ");
        let (closed, action) = crate::ui_kit::Confirm::new(window_id, "delete", &heading)
            .tone(crate::ui_kit::Tone::Danger)
            .actions("Delete", "Cancel", None)
            .detail(&detail)
            .show(ctx, true, |ui| {
                painted = ui.is_visible() && !ui.is_sizing_pass();
                if !with.is_empty() {
                    crate::ui_kit::text(ui, tr("Also deletes"), crate::ui_kit::Text::Report("also_deletes", false));
                }
                if !fail.is_empty() {
                    crate::ui_kit::text(ui, &format!("{}: {}", tr("Will fail"), fail.join(", ")), crate::ui_kit::Text::Report("will_fail", true));
                }
            });
        ok = action == crate::ui_kit::Action::Ok;
        cancel = closed || action == crate::ui_kit::Action::Cancel;
        app.viewport.dialog_rect = crate::scenario::rect_of("dialog:window").filter(|_| painted);
    } else {
        let response = window.open(&mut keep).show(ctx, |ui| {
            painted = ui.is_visible() && !ui.is_sizing_pass();
            let mut collapsed = d.collapsed;
            // A study/configuration owns Enter for its cells, including when folded.
            let cell_enter = matches!(&d.kind, Kind::Motion(k) if k.wide()) || matches!(&d.kind, Kind::Material { editor, .. } if editor.editing());
            if cell_enter && collapsed {
                ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
            }
            let mut symbol_clicked = false;
            let mut body = |ui: &mut egui::Ui, d: &mut Dialog| {
                d.sync_fillet_chain(&app.session);
                d.sync_input_chains(&app.session);
                let error = d.error.as_deref().or(app.preview.error.as_deref());
                // Section Analysis saves numeric planes and slice widths. No expression
                // survives for the command to turn into a parameter.
                let unknown = match d.kind {
                    Kind::Section { .. } => None,
                    _ => crate::tool_form::unknown_variable(&app.session.doc, error),
                };
                let (accepted, fields) = crate::tool_form::value_fields(ctx, unknown, || dense::rows(app, ctx, d, ui));
                enter |= accepted;
                value_fields = fields;
                d.sync_fillet_chain(&app.session);
                d.sync_input_chains(&app.session);
                if cell_enter {
                    ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
                }
                let text = app.applying.as_ref().map(|job| {
                    let seconds = ((crate::now_ms() - job.started) / 1000.0).floor().max(0.0);
                    tr!("dialog.computing", seconds = &format!("{seconds:.0}"))
                });
                crate::ui_kit::ComputeStatus { text, busy: app.applying.is_some() || app.preview.busy, applying: app.applying.is_some() }
            };
            let (closed, action) = if weld {
                let dialog = std::cell::RefCell::new(&mut d);
                host.with_diagram(
                    ui,
                    |ui| body(ui, &mut dialog.borrow_mut()),
                    (crate::weld_panel::diagram_height(&t), |ui: &mut egui::Ui| {
                        if let Kind::Weld(state) = &dialog.borrow().kind {
                            symbol_clicked = crate::weld_panel::diagram(ui, &state.panel, &t);
                        }
                    }),
                )
            } else {
                host.show(ui, manager.then_some(&mut collapsed), |ui| body(ui, &mut d))
            };
            // the pinned symbol's Reset position button (W17); a click on the drawing itself opens
            // the symbol editor through the panel
            if symbol_clicked {
                crate::dialogs_weld::event(app, &mut d, crate::weld_panel::WeldPanelEvent::SymbolPlaceReset);
            }
            if weld {
                crate::dialogs_weld::symbol_window(app, &mut d, &ui.ctx().clone());
            }
            if let Some(size) = &sized
                && !collapsed
            {
                resize = size.edges(ui, side, host.panel.last_body_scrollbar(ui.ctx()));
            }
            d.reset_scroll = false;
            d.collapsed = collapsed;
            cancel |= closed;
            if app.issue_report.draft.is_none() {
                match action {
                    crate::ui_kit::Action::Ok => {
                        ok = true;
                        apply_again = false;
                    }
                    crate::ui_kit::Action::Cancel => {
                        if (!app.esc_handled && escape_routed_here) || !ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                            cancel = true;
                        }
                    }
                    crate::ui_kit::Action::Apply => {
                        ok = true;
                        apply_again = true;
                        // The click leaves the Apply button holding the keyboard, and Enter only
                        // runs OK with nothing focused: hand it back so the next Enter or Done
                        // after Apply ends the run (#6940).
                        if let Some(id) = ctx.memory(|m| m.focused()) {
                            ctx.memory_mut(|m| m.surrender_focus(id));
                        }
                    }
                    crate::ui_kit::Action::None => {}
                }
            }
        });
        if let Some(size) = &sized {
            size.apply(ctx, resize, host.panel.width, host.panel.last_body_height(ctx), vp);
        }
        app.viewport.dialog_rect = response.filter(|_| painted).map(|r| r.response.rect);
        settle_bar_docked(ctx, by_bar, moved, app.viewport.dialog_rect);
        // A card along the bottom, or a raised one, stayed where it was, so where a drag let go of
        // it docks nothing.
        if !placed_low && let (Some(by), Some(rect)) = (crate::frame::dock_dropped(ctx, drag_key), app.viewport.dialog_rect) {
            let offset = crate::frame::dock_offset_of(ctx, drag_key, d.opened);
            bar_drop(app, ctx, (dock_key, drag_key), drag_bounds, rect.translate(by), offset, docked - edge);
        }
        // OK and Cancel in the view's corner do what the dialog's own do (#6709).
        if app.issue_report.draft.is_none() {
            match corner {
                Some(crate::ui_kit::Action::Ok) if ok_enabled => {
                    ok = true;
                    apply_again = false;
                }
                Some(crate::ui_kit::Action::Cancel) => cancel = true,
                _ => {}
            }
        }
        app.viewport.corner_ok = ok_enabled;
    }
    // A card on the bottom edge, or a raised one, stood on last frame's height: when this frame's
    // differs by more than a point, the next frame places it again.
    if placed_low
        && let Some(now) = crate::ui_kit::Panel::last_full_height(ctx, window_id)
        && full_height.is_none_or(|before| (before - now).abs() > 1.0)
    {
        ctx.request_repaint();
    }
    if let Some(r) = app.viewport.dialog_rect {
        crate::scenario::publish_rect("dialog:outer", r);
        crate::scenario::publish_target("dialog:card", r);
    }
    // Endplate Connector's Edit Plate window, beside the dialog.
    let plate_window = |d: &Dialog| match &d.kind {
        Kind::EndPlate(k) => k.canvas.window_rect,
        _ => None,
    };
    let was = (placed_around, plate_window(&d));
    if let Kind::EndPlate(k) = &mut d.kind {
        crate::end_plate_canvas::show_window(app, ctx, k, ok_enabled);
        // Make EP-n… applies the type as edited first: its ends move once that is in.
        if crate::end_plate_canvas::split_asks_ok(k) && ok_enabled {
            ok = true;
            apply_again = false;
        }
    }
    // The OK and Cancel pair in the view's corner was placed this frame around where the dialog
    // and the window stood last frame: once they move, it takes its place on the next.
    if takes_full_height(&d.kind) && was != (app.viewport.dialog_rect, plate_window(&d)) {
        ctx.request_repaint();
    }
    value_fields.extend(crate::ui_kit::canvas_value_fields(ctx));
    // Without value boxes in the view (#9479), the keyboard the window's opening or a pick gives
    // the box goes to the form's value field, once the form has drawn one.
    if d.focus && !crate::canvas::boxes_shown(ctx) && !value_fields.is_empty() {
        d.focus = false;
        d.restore_value_focus = true;
    }
    // A required pick still missing: neither a pick nor a click in the view (which asks for the
    // field the click took the keyboard from) gives it to a value field yet (#25925).
    if d.awaits_required_pick() {
        d.restore_value_focus = false;
    }
    // The editor loses the keyboard while the click is still being handled, possibly in a later
    // pass of the same frame, so give it back once the pointer is idle again.
    let pointer_busy = ctx.input(|i| i.pointer.any_down() || i.pointer.any_pressed() || i.pointer.any_released());
    if d.restore_value_focus && !pointer_busy {
        d.restore_value_focus = false;
        let target = value_fields.iter().find(|(id, _)| Some(*id) == d.value_focus).or_else(|| value_fields.first());
        if let Some(&(id, length)) = target {
            d.focus = false;
            ctx.memory_mut(|memory| memory.request_focus(id));
            if let Some(mut state) = egui::text_edit::TextEditState::load(ctx, id) {
                state
                    .cursor
                    .set_char_range(Some(egui::text_selection::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(length))));
                state.store(ctx, id);
            }
        }
    }
    if d.restore_value_focus {
        ctx.request_repaint();
    } else {
        d.value_focus = ctx.memory(|memory| memory.focused()).filter(|id| value_fields.iter().any(|(field, _)| field == id));
        // A value field clicked into: the pick field no longer waits.
        if d.value_focus.is_some() {
            d.awaiting_pick = false;
            d.pick_refused = None;
        }
    }
    d.had_keyboard_focus = ctx.memory(|m| m.focused()).is_some();
    // Each prompt draws only for its own dialog, so both run (`|`, not `||`).
    let preset_prompt = crate::hole_presets::name_prompt(ctx, &mut d, &mut app.preferences.hole_presets, &app.session.doc)
        | crate::personal_sheet_rules::name_prompt(ctx, &mut d, &mut app.preferences.personal_sheet_rules, &app.session.doc)
        | crate::thread_sizes::name_prompt(ctx, &mut d, &mut app.preferences.thread_sizes, &app.session.doc)
        | opacity_card;
    crate::sheet_rule_library::run_request(app, &mut d);
    if preset_prompt {
        enter = false;
        ok = false;
        cancel = false;
    }
    // New Sketch: the dialog waits while its sketch is drawn.
    if std::mem::take(&mut d.new_sketch) {
        crate::command_sketch::begin(app, d, None);
        return;
    }
    // Keyboard: Enter applies (from a value field, or with nothing focused), Esc cancels.
    let enter_free = ctx.input(|i| i.key_pressed(egui::Key::Enter));
    let esc = escape_pressed && !crate::tool_form::filter_claimed_escape(ctx);
    let nothing_focused = ctx.memory(|m| m.focused().is_none());
    let canvas_enter = enter_free
        && ctx
            .memory(|m| m.had_focus_last_frame(egui::Id::unique("sc_canvas_value")) || m.had_focus_last_frame(egui::Id::unique("sc_canvas_value2")));
    let enter_applies = enter_applies(&d);
    let report_active = app.issue_report.draft.is_some();
    let confirm = std::mem::take(&mut d.confirm);
    // A bare Enter in sketch Mirror goes on to the empty line field first (#24829).
    let moved_on = enter_free
        && nothing_focused
        && !(enter || canvas_enter || confirm || preset_prompt || report_active)
        && app.applying.is_none()
        && crate::sketch_modify_ui::enter_moves_on(app, &mut d);
    if !preset_prompt
        && !report_active
        && !moved_on
        && enter_applies
        && app.applying.is_none()
        && (enter || canvas_enter || (enter_free && nothing_focused) || confirm)
    {
        ok = true;
        // Shift+Enter makes an Extrude a new body, whatever it would have joined or cut (#18455).
        // Only a key press does: the OK button and a rebound OK key keep the dialog's choice.
        // The Shift is the one the Enter press itself carried, not the keyboard's state when the
        // frame is read: Shift pressed or released in the same frame must not change the answer.
        let enter_shift = ctx.input(|i| {
            i.events.iter().any(|e| matches!(e, egui::Event::Key { key: egui::Key::Enter, pressed: true, modifiers, .. } if modifiers.shift))
        });
        if (enter || canvas_enter || enter_free) && enter_shift && d.editing.is_none() {
            make_new_body(&mut d);
        }
    }
    if !preset_prompt && !report_active && esc && !app.esc_handled && escape_routed_here {
        app.esc_handled = true;
        // Places the user just accumulated are cancelled first; the dialog closes on the next Esc.
        // While an apply computes, Escape belongs to that operation: this branch must not swallow
        // the press that ends it (#14205).
        let cleared = app.applying.is_none() && d.cancel_pending_places();
        if !cleared {
            cancel = true;
        }
    }
    // A plane picked for a new sketch starts it right away.
    let mut then_start = None;
    if matches!(d.kind, Kind::Sketch)
        && d.extra.remove("fixed_plane").and_then(|v| v.as_bool()).unwrap_or(false)
        && let Some(sel) = d.inputs.first().and_then(|i| i.items.first())
        && let Some(mut plane) = crate::sketch_attachment_ui::face_plane(app, sel)
    {
        plane["fixed"] = json!(true);
        let before = app.settled_cam();
        let mut params = json!({"plane":plane});
        if app.preferences.sketch_face_activates_part {
            params["activate_part"] = json!(true);
        }
        match app.run("sketch.create", params) {
            Ok(_) => {
                app.look_at_opened_sketch(before);
                cancel = true;
                then_start = d.then_start;
            }
            Err(error) => d.refuse(app, error),
        }
    }
    if matches!(d.kind, Kind::Sketch)
        && !cancel
        && d.error.is_none()
        && let Some(sel) = d.inputs.first().and_then(|i| i.items.first()).cloned()
    {
        match start_sketch(app, &sel) {
            Ok(()) => {
                cancel = true;
                then_start = d.then_start;
            }
            Err(error) => d.refuse(app, error),
        }
    }
    cancel |= !keep;
    // A Mirror whose preview has not set its operation yet sets it now (#17377).
    if ok && !cancel {
        crate::preview::decide_mirror_operation(app, &mut d);
    }
    // A window still choosing its operation applies once its check is in (#6901).
    let ok = crate::op_auto::hold_ok(&mut d, ok, &mut apply_again, cancel);
    if ok && !cancel && app.applying.is_none() {
        d.repeat_after_apply = apply_again;
        // Only components picked, not moved, and Capture All Positions unticked: nothing to do.
        let nothing_to_run = crate::dialogs_move::nothing_to_run(app, &d);
        // Saved edges that no longer exist are not dropped unasked (#26245).
        let missing_edges = holds_missing_edges(&d);
        // Edit Text applies its own way: its live changes and OK are one undo step.
        let run = match &mut d.kind {
            _ if missing_edges => Some(Err(MISSING_EDGES.to_string())),
            Kind::Text(k) => Some(crate::sketch_text::apply(app, k)),
            Kind::ChatContext => Some(crate::agent_chat::pick_done(app, &d)),
            Kind::InsertDrawing(p) if p.opens_design() => Some(crate::dialogs_insert_drawing::apply_open(app, p)),
            Kind::Move { .. } if nothing_to_run => Some(Ok(())),
            // The net editor's changes ran as they were made: OK keeps them.
            Kind::TsplineEdit(_) => Some(Ok(())),
            _ => match begin_applying(app, &d) {
                // Computing: the dialog stays, saying so, until it is in.
                Some(job) => {
                    app.applying = Some(job);
                    None
                }
                None => Some(run_primed(app, &d)),
            },
        };
        match run {
            Some(Ok(())) => {
                applied = true;
                cancel = !apply_again;
                adopted = d.previews();
            }
            Some(Err(e)) => d.refuse(app, e),
            None => {}
        }
    }
    // Adopt the complete transaction. Never rerun a Boolean on the window thread.
    let finished = if cancel { None } else { app.applying.as_mut().and_then(Applying::finished) };
    // Preferences received after this frame's renderer setup take effect next frame.
    // Keep the result ready until the viewport will consume the prepared quality: the quality
    // this window set up this frame, never the process-wide level, which another window in the
    // process can set at any time (each test's window does, every frame).
    #[cfg(test)]
    another_window_sets_quality();
    let finished = if finished.is_some() && crate::prefs::drawn_quality(app) != display_quality(app) {
        if let Some(job) = app.applying.as_mut() {
            job.ready = finished;
        }
        ctx.request_repaint();
        None
    } else {
        finished
    };
    if let Some(result) = finished {
        let commands = app.applying.as_ref().map(|job| job.cmds.clone());
        let quality = app.applying.as_ref().map(|job| job.quality);
        let started = app.applying.as_ref().map_or_else(crate::now_ms, |job| job.started);
        app.applying = None;
        let current = apply_commands(app, &d).ok();
        let source_current = result.as_ref().is_ok_and(|prepared| prepared.is_current(&app.session));
        if current.is_some() && current != commands && source_current {
            app.applying = begin_applying(app, &d);
        } else if current != commands && source_current {
            d.refuse(app, "the feature inputs changed while computing".into());
        } else if source_current && quality.is_some_and(|quality| quality != display_quality(app)) {
            // A different display quality needs new plans, never another Boolean evaluation.
            match result {
                Ok(prepared) => {
                    app.applying = warm_applying(app, prepared, current.unwrap_or_default(), started);
                    if app.applying.is_none() {
                        d.refuse(app, "the display quality changed while computing".into());
                    }
                }
                Err(error) => d.refuse(app, error),
            }
        } else {
            let run = result.and_then(|prepared| adopt_dialog(app, prepared, &d));
            match run {
                Ok(()) => {
                    cancel = !apply_again;
                    applied = true;
                    adopted = true;
                }
                Err(error) => d.refuse(app, error),
            }
        }
        // Not computing again: the computation ended, applied or refused (saying why).
        if app.applying.is_none() {
            let outcome = match &d.error {
                Some(why) if !applied => crate::operations::Outcome::Failed(why.clone()),
                _ => crate::operations::Outcome::Done,
            };
            crate::operations::ended(app, "apply", outcome);
        }
    }
    if applied && apply_again {
        d.preselection = None;
        d.other_hole_placement = None;
        if let Kind::Weld(state) = &mut d.kind {
            crate::dialogs_weld::applied_again(app, state);
        }
        for input in &mut d.inputs {
            input.items.clear();
        }
        // The edges picked for the feature just applied belong to it: a Tangent Chain toggle must
        // not bring them back into the next one.
        d.picked_edges.clear();
        d.missing_edges.clear();
        // The name typed went to the feature just applied (#18668).
        d.extra.remove("feature_edit_name");
        // Target Bodies follow the next feature's picks afresh: the box emptied here
        // was not cleared by hand.
        d.auto_targets = AutoTargets::default();
        d.active = 0;
        d.error = None;
        d.refused = None;
        d.repeat_after_apply = false;
        // Keep the visible Move/Copy settings, but never replay the transform accumulated
        // by switching move types on the next selection (#32956).
        if matches!(d.kind, Kind::Move { .. }) {
            d.extra.retain(|key, _| matches!(key.as_str(), "object" | "copy" | "capture" | "keep_axes" | "order"));
        }
        // The next section starts square to its plane, turning about the view's centre.
        if let Kind::Section { rx, ry, .. } = &mut d.kind {
            (*rx, *ry) = ("0 deg".into(), "0 deg".into());
            for key in ["turn0", "pivot", "pivot_grab"] {
                d.extra.remove(key);
            }
        }
        let _ = app.session.execute("select.clear", &json!({}));
    }
    if applied && d.editing.is_none() {
        remember(app, &d);
        crate::hole_presets::remember_last(app, &d);
        if let Some(distance) = remembered_extrude_distance(app, &d) {
            app.preferences.extrude_last_distance = distance;
        }
        if let Some(radius) = remembered_fillet_radius(app, &d) {
            app.last_fillet_radius = radius;
        }
    }
    // The weld just made tells what its builder said of it (#24180 W19): in the panel kept open
    // for the next bead, or on the status line when the dialog closes.
    if applied && matches!(d.kind, Kind::Weld(_)) {
        crate::dialogs_weld::applied(app, &mut d, apply_again);
    }
    // Cancel while computing: the result goes (its worker stops at its next feature).
    if cancel && !applied && app.applying.take().is_some() {
        crate::operations::ended(app, "apply", crate::operations::Outcome::Cancelled);
    }
    if cancel
        && !applied
        && let Kind::Appearance(k) = &mut d.kind
    {
        crate::dialogs_appearance::cancelled(app, k);
    }
    if cancel
        && !applied
        && let Kind::TsplineEdit(e) = &d.kind
    {
        let _ = crate::tspline_edit::cancelled(app, e);
    }
    if !keep || cancel {
        app.session.feature_edit_sketch = None;
        crate::command_sketch::closed(app, applied);
        crate::dialogs_motion::closed(app, &mut d, applied);
        if !applied && let Kind::InsertDrawing(p) = &d.kind {
            crate::dialogs_insert_drawing::cancel_open(app, p);
        }
        if let Kind::Text(k) = &mut d.kind {
            crate::sketch_text::closed(app, k, applied);
        }
    }
    // The edited text's outlines are new curves: the old selection would name stale ids.
    if applied && matches!(d.kind, Kind::Text(_) | Kind::TextMove(_)) {
        let _ = app.session.execute("select.clear", &json!({}));
    }
    let split = match &mut d.kind {
        Kind::EndPlate(k) => crate::end_plate_canvas::split_due(k, applied, app.applying.is_some()),
        _ => None,
    };
    if keep && !cancel {
        // The canvas follows Edit Text's fields.
        if let Kind::Text(k) = &mut d.kind
            && let Some(result) = crate::sketch_text::preview(app, k)
        {
            d.error = result.err();
        }
        app.dialog = Some(d);
    } else if let Some((_, marker)) = d.editing {
        if applied {
            app.editing_state = None;
            if !adopted && app.session.doc.marker != marker {
                let _ = roll_marker(app, marker);
            }
        } else {
            restore_editing(app, marker);
        }
    } else if !applied {
        d.restore_preselection(&mut app.session);
    }
    // The shortcut that asked for this sketch starts its tool in it.
    if let Some(id) = then_start {
        app.start(id);
    }
    if let Some(split) = split {
        crate::end_plate_canvas::split(app, split);
    }
}

/// The values retained after a command succeeds; selection-dependent values are refreshed.
#[derive(Clone, Debug)]
pub(crate) struct RememberedCommand {
    kind: Kind,
    extra: serde_json::Map<String, Value>,
}

/// Whether two dialog kinds are the same command (a chamfer is not a fillet).
fn same_command(a: &Kind, b: &Kind) -> bool {
    let Some(command) = dense::command(a) else { return false };
    dense::command(b) == Some(command)
}

/// Dialog values that are safe to reuse; picks and document-specific editors are excluded.
fn rememberable(kind: &Kind) -> bool {
    matches!(
        kind,
        Kind::Mirror
            | Kind::Extrude { .. }
            | Kind::Revolve { .. }
            | Kind::Fillet { .. }
            | Kind::PatternRect { .. }
            | Kind::PatternCirc { .. }
            | Kind::Loft { .. }
            | Kind::Sweep { .. }
            | Kind::MeshConvert { .. }
            | Kind::MeshSectionStack { .. }
            | Kind::Construct { .. }
            | Kind::PathPlane { .. }
            | Kind::Rib { .. }
            | Kind::DeleteFaces { .. }
            | Kind::Thread { .. }
            | Kind::BoundaryFill { .. }
            | Kind::Align { .. }
            | Kind::PathPattern { .. }
            | Kind::Section { .. }
            | Kind::Move { .. }
            | Kind::Hole { .. }
            | Kind::Primitive { .. }
            | Kind::Combine { .. }
            | Kind::Shell { .. }
            | Kind::Dome { .. }
            | Kind::VertexChamfer { .. }
            | Kind::Draft { .. }
            | Kind::OffsetPlane { .. }
            | Kind::AnglePlane { .. }
            | Kind::Scale { .. }
            | Kind::OffsetFaces { .. }
            | Kind::TransformFace { .. }
            | Kind::Stock { .. }
            | Kind::Pipe { .. }
            | Kind::SolidSweep { .. }
            | Kind::Emboss { .. }
            | Kind::ViewDxf { .. }
            | Kind::SketchModify(_)
            | Kind::Sheet(
                crate::dialogs_sheet::Sm::Perforate { .. }
                    | crate::dialogs_sheet::Sm::Hem { .. }
                    | crate::dialogs_sheet::Sm::Fold { .. }
                    | crate::dialogs_sheet::Sm::Path { .. }
                    | crate::dialogs_sheet::Sm::Flange { .. }
                    | crate::dialogs_sheet::Sm::Hardware { .. }
                    | crate::dialogs_sheet::Sm::Unfold { .. },
            )
            | Kind::Surface(_)
            | Kind::Plastic(
                crate::dialogs_plastic::Pl::Boss { .. }
                    | crate::dialogs_plastic::Pl::Lip { .. }
                    | crate::dialogs_plastic::Pl::Rest { .. }
                    | crate::dialogs_plastic::Pl::SnapFit { .. },
            )
            | Kind::Frame(_)
            | Kind::EndCap(_)
            | Kind::Dogbone(_)
            | Kind::TabSlot(_)
            | Kind::CellGrid(_)
            | Kind::LivingHinge(_)
    )
}

fn remembered_extra_keys(kind: &Kind) -> &'static [&'static str] {
    match dense::command(kind) {
        Some("solid.extrude") => &["convention"],
        Some("solid.revolve") => &["angle2", "direction"],
        Some("solid.shell") => &["direction", "tangent_chain"],
        Some("solid.fillet") => &["type", "fit", "corner", "radius2", "mid", "radii", "swap_ends", "smooth"],
        Some("solid.mirror") => &["combine"],
        Some("solid.pattern.rectangular") => {
            &["alignment", "reversed", "alignment2", "reversed2", "distance1", "distance2", "copy_at_end1", "copy_at_end2", "join"]
        }
        Some("solid.pattern.circular") => &["alignment", "reversed", "join"],
        Some("solid.hole") => &["all_points", "flip"],
        Some("solid.align") => &["from_snap", "to_snap"],
        Some("solid.boundary_fill") => &["remove_tools"],
        Some("solid.thread") => &["modeled"],
        Some("solid.move") => &["copy"],
        Some("solid.coil") => &["section", "section_position", "start_angle", "clockwise", "reversed"],
        _ => &[],
    }
}

/// Keep the options and values of an applied dialog for the next one of the same command.
pub(crate) fn remember(app: &mut SolveApp, dialog: &Dialog) {
    if !app.preferences.remember_dialog_values {
        return;
    }
    let kind = &dialog.kind;
    // Constrain keeps its rule and that rule's value, never its picks (#27345).
    if let Kind::Assembly(crate::dialogs_assembly::Asm::Constrain(f)) = kind {
        crate::dialogs_constrain::remember(app, f, &dialog.inputs);
        return;
    }
    if !rememberable(kind) {
        return;
    }
    let extra =
        remembered_extra_keys(kind).iter().filter_map(|key| dialog.extra.get(*key).map(|value| ((*key).to_string(), value.clone()))).collect();
    keep_applied(app, kind.clone(), extra);
}

/// Keep `kind` as the last applied dialog of its command, in place of the one kept before.
pub(crate) fn keep_applied(app: &mut SolveApp, kind: Kind, extra: serde_json::Map<String, Value>) {
    let Some(command) = dense::command(&kind) else { return };
    app.remembered_commands.retain(|remembered| dense::command(&remembered.kind) != Some(command));
    app.remembered_commands.push(RememberedCommand { kind, extra });
}

/// A new dialog starts from what the last one of its command applied. Picks and context-dependent
/// values come from the newly constructed dialog instead.
fn recall(app: &SolveApp, dialog: &mut Dialog) {
    if !app.preferences.remember_dialog_values {
        return;
    }
    let Some(last) = app.remembered_commands.iter().find(|entry| same_command(&entry.kind, &dialog.kind)) else { return };
    let mut next = last.kind.clone();
    match (&mut next, &dialog.kind) {
        (Kind::Extrude { smart, to_offset, start, offset_start, .. }, Kind::Extrude { smart: fresh, to_offset: fresh_offset, .. }) => {
            *smart = fresh.clone();
            *to_offset = fresh_offset.clone();
            // From Object picks are not recalled; keep their retained offset visible.
            *offset_start |= !start.is_empty();
        }
        (Kind::Revolve { axis, .. }, Kind::Revolve { axis: fresh, .. }) => *axis = fresh.clone(),
        (Kind::PathPlane { sketch, .. }, Kind::PathPlane { sketch: fresh, .. }) => *sketch = *fresh,
        // The sizes come back; which ends an edit could not find belonged to that edit.
        (Kind::EndCap(c), Kind::EndCap(_)) => c.unresolved.clear(),
        (Kind::Thread { designation, suggested, of, side, .. }, Kind::Thread { suggested: fresh_suggested, of: fresh_of, side: fresh_side, .. }) => {
            // A remembered auto-suggestion belonged to the old face: the new face gets its own,
            // and its side, whose classes the Class row offers. An authored designation stays.
            if suggested.as_deref() == Some(designation.as_str()) {
                *designation = fresh_suggested.clone().unwrap_or_default();
            }
            *suggested = fresh_suggested.clone();
            *of = fresh_of.clone();
            *side = fresh_side.clone();
        }
        (Kind::BoundaryFill { cells, of, at, .. }, Kind::BoundaryFill { cells: fresh_cells, of: fresh_of, at: fresh_at, .. }) => {
            *cells = fresh_cells.clone();
            *of = fresh_of.clone();
            *at = fresh_at.clone();
        }
        (
            Kind::SketchModify(crate::sketch_modify_ui::Mod::Equation { three_d, z, .. }),
            Kind::SketchModify(crate::sketch_modify_ui::Mod::Equation { three_d: fresh, .. }),
        ) => {
            // 3D Sketch is the sketch's option, not the last dialog's, and a plane sketch shows no
            // z(t) row: a recalled formula there could neither be seen nor cleared (#12662).
            *three_d = *fresh;
            if !*fresh {
                z.clear();
            }
        }
        (Kind::Hole { opts, .. }, Kind::Hole { opts: fresh, .. }) => opts.refs = fresh.refs.clone(),
        (Kind::Primitive { at, .. }, Kind::Primitive { at: fresh, .. }) => *at = *fresh,
        // Whether to place the tool, and the next rule's values, come back; the rules added were
        // picked on that Combine's bodies, so a new Combine picks its own (#23542).
        (Kind::Combine { placement, .. }, Kind::Combine { placement: fresh, .. }) => placement.rules = fresh.rules.clone(),
        // The spacing and slabs come back; where the stack starts and ends belonged to that body
        // and plane, so a new one spans its body again.
        (Kind::MeshSectionStack { from, to, .. }, Kind::MeshSectionStack { from: fresh_from, to: fresh_to, .. }) => {
            *from = fresh_from.clone();
            *to = fresh_to.clone();
        }
        // The rule comes back with its own value; the Offset under it starts in this design's unit.
        (Kind::Assembly(crate::dialogs_assembly::Asm::Constrain(f)), Kind::Assembly(crate::dialogs_assembly::Asm::Constrain(fresh))) => {
            f.offset.clone_from(&fresh.offset);
        }
        (Kind::Sweep { opts, .. }, Kind::Sweep { opts: fresh, .. }) => opts.direction = fresh.direction,
        (
            Kind::Surface(crate::dialogs_surface::Surf::Revolve { axis, .. }),
            Kind::Surface(crate::dialogs_surface::Surf::Revolve { axis: fresh, .. }),
        ) => *axis = fresh.clone(),
        (Kind::Surface(crate::dialogs_surface::Surf::Sweep(opts)), Kind::Surface(crate::dialogs_surface::Surf::Sweep(fresh))) => {
            opts.direction = fresh.direction;
        }
        // The distance, tolerance and Flip come back; the link an Edit changed belonged to that
        // curve, so a new Offset Curve adds one of its own.
        (Kind::Surface(crate::dialogs_surface::Surf::OffsetCurve(o)), _) => o.link = None,
        (Kind::Surface(crate::dialogs_surface::Surf::Helix(o)), _) => o.link = None,
        // The Continuity row and Join come back; each curve's own continuity and strength were
        // kept on that dialog's picks, so a new one starts with its own (#24168 review).
        (
            Kind::Surface(crate::dialogs_surface::Surf::Boundary { curves, .. }),
            Kind::Surface(crate::dialogs_surface::Surf::Boundary { curves: fresh, .. }),
        ) => curves.clone_from(fresh),
        (
            Kind::Surface(crate::dialogs_surface::Surf::Trim { direction, face_normal, .. }),
            Kind::Surface(crate::dialogs_surface::Surf::Trim { direction: fresh, face_normal: fresh_normal, .. }),
        ) => {
            *direction = *fresh;
            *face_normal = *fresh_normal;
        }
        (Kind::Sheet(crate::dialogs_sheet::Sm::Flange { own, .. }), Kind::Sheet(crate::dialogs_sheet::Sm::Flange { own: fresh, .. })) => {
            *own = fresh.clone();
        }
        (Kind::Plastic(crate::dialogs_plastic::Pl::SnapFit { hook, .. }), Kind::Plastic(crate::dialogs_plastic::Pl::SnapFit { hook: fresh, .. })) => {
            *hook = *fresh;
        }
        // The Plate and the Bend axis follow the new area, so the next dialog starts from its own.
        (Kind::LivingHinge(previous), Kind::LivingHinge(fresh)) => {
            previous.plate_filled = fresh.plate_filled;
            previous.axis_set = fresh.axis_set;
        }
        // The points an edit loaded belonged to that edit, and the tubes picked to that dialog.
        // Ghost Frame Members is unticked whenever the dialog opens. Corner Type and Flip come
        // back; the overrides belonged to the last one's picks.
        (Kind::Frame(previous), Kind::Frame(fresh)) => {
            previous.whole = fresh.whole;
            previous.path.clone_from(&fresh.path);
            previous.refs.clone_from(&fresh.refs);
            previous.pair_ids.clone_from(&fresh.pair_ids);
            previous.ghost = fresh.ghost;
            previous.picked_tubes.clear();
            previous.overrides.clone_from(&fresh.overrides);
        }
        _ => {}
    }
    let fresh_mode = mode_inputs_key(&dialog.kind);
    dialog.kind = next;
    // The remembered mode needs its own inputs (Rotate an Axis, Multiple Hole its points);
    // the fresh selection of the first input stays.
    if mode_inputs_key(&dialog.kind) != fresh_mode {
        let rebuilt = match &dialog.kind {
            Kind::Move { mode, .. } => Some(crate::dialogs_move::inputs(*mode)),
            Kind::Hole { opts, .. } if opts.multiple => Some(multiple_hole_inputs()),
            Kind::Hole { .. } => Some(single_hole_inputs()),
            _ => None,
        };
        if let Some(mut inputs) = rebuilt {
            let keep = matches!(dialog.kind, Kind::Move { .. });
            if keep && let (Some(fresh), Some(first)) = (dialog.inputs.first(), inputs.first_mut()) {
                first.items = fresh.items.clone();
            }
            dialog.inputs = inputs;
            dialog.active = 0;
        }
    }
    for key in remembered_extra_keys(&dialog.kind) {
        if let Some(value) = last.extra.get(*key) {
            dialog.extra.insert((*key).to_string(), value.clone());
        } else {
            dialog.extra.remove(*key);
        }
    }
}

/// Which mode-dependent input set a dialog shows (`None` for dialogs whose inputs don't change).
fn mode_inputs_key(kind: &Kind) -> Option<usize> {
    match kind {
        Kind::Move { mode, .. } => Some(*mode),
        Kind::Hole { opts, .. } => Some(usize::from(opts.multiple)),
        _ => None,
    }
}

/// Whether Enter (and a right-click in the viewport) runs OK: not where there is no OK, a
/// deletion's confirmation, a table that takes Enter for its cells (configurations, a study's
/// keys), or a material being edited.
/// An Extrude that is being made (not edited) becomes a new body: the operation is New and no
/// longer chosen for the user, and the bodies it would have joined or cut are let go.
fn make_new_body(d: &mut Dialog) {
    let Kind::Extrude { operation, auto_op, .. } = &mut d.kind else { return };
    *operation = 0;
    *auto_op = false;
    targets::clear(d);
}

fn enter_applies(d: &Dialog) -> bool {
    !matches!(d.kind, Kind::Sketch | Kind::Measure { .. } | Kind::ConfirmDelete { .. })
        && !matches!(&d.kind, Kind::Motion(k) if k.wide())
        && !matches!(&d.kind, Kind::Material { editor, .. } if editor.editing())
}

/// Dialog OK (`ui.dialog_ok`, a key of the user's choosing, #17416): runs OK in the open dialog on
/// the next frame, as Enter does, in the dialogs where Enter runs OK. Otherwise the status line
/// says there is no OK to run.
pub(crate) fn confirm(app: &mut SolveApp) {
    match app.dialog.as_mut() {
        Some(d) if enter_applies(d) => d.confirm = true,
        _ => {
            let text = tr!(app, "ui.dialog_ok_none").to_owned();
            app.set_status(text, false);
        }
    }
}

/// Empty pen and finger taps use the same validation and application as OK.
/// Keep this list explicit: drawing tools and tools that place points keep their clicks.
pub(crate) fn finish_on_empty_tap(app: &mut SolveApp) -> bool {
    use crate::sketch_modify_ui::Mod;
    let supported = app.dialog.as_ref().is_some_and(|d| {
        if d.awaiting_pick || (matches!(d.kind, Kind::SketchModify(Mod::PatternCirc { .. })) && d.active == 1) {
            return false;
        }
        matches!(
            d.kind,
            Kind::Move { .. }
                | Kind::Scale { .. }
                | Kind::TransformFace { .. }
                | Kind::PatternRect { .. }
                | Kind::PatternCirc { .. }
                | Kind::PathPattern { .. }
                | Kind::SketchModify(
                    Mod::Move { .. } | Mod::Transform { .. } | Mod::Scale { .. } | Mod::PatternRect { .. } | Mod::PatternCirc { .. }
                )
        )
    });
    if !supported || app.applying.is_some() || app.tool.is_some() {
        return false;
    }
    confirm(app);
    true
}

/// A right-click in the viewport with a dialog open confirms its active input (#6159): it goes
/// on to the next input that is still empty, and when there is none, runs OK as Enter does.
/// An empty input the dialog can't make its feature without stays active, and the status line
/// says what to pick.
pub(crate) fn right_click(app: &mut SolveApp) {
    let Some(mut d) = app.dialog.take() else { return };
    if enter_applies(&d) && app.applying.is_none() {
        // Coil can use its own section and direction, so empty pick fields do not stop OK.
        let coil = matches!(d.kind, Kind::Primitive { cmd: "solid.coil", .. });
        let empty = |i: &usize| !coil && input_needs_pick(&d, *i);
        let count = d.visible_input_count();
        let next = (d.active.saturating_add(1)..count).chain(0..d.active.min(count)).find(empty);
        match d.active_input().filter(|_| d.active < count && input_needs_pick(&d, d.active)) {
            // An empty input is optional when the dialog makes its feature without it.
            Some(input) if apply_commands(app, &d).is_err() => app.set_status(pick_first(input), false),
            _ => {
                // Moving on, the hint about an input before is out of date.
                if app.status.as_ref().is_some_and(|(text, _, error)| !error && d.inputs.iter().any(|i| *text == pick_first(i))) {
                    app.status = None;
                }
                match next {
                    Some(i) => {
                        d.active = i;
                        d.error = None;
                    }
                    None => d.confirm = true,
                }
            }
        }
    }
    app.dialog = Some(d);
}

/// Where an edited list input keeps the rows its saved references (under `key`) were shown as.
fn saved_rows_key(key: &str) -> String {
    format!("{key}:shown")
}

/// An edited list input's saved references, each with the row it was shown as: a row still
/// picked sends its own reference, so a fixed point or a component origin stays what it was.
fn saved_rows(d: &Dialog, key: &str) -> Vec<(Sel, Value)> {
    let list = |k: &str| d.extra.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
    list(&saved_rows_key(key)).into_iter().zip(list(key)).filter_map(|(shown, saved)| Some((serde_json::from_value(shown).ok()?, saved))).collect()
}

/// Whether input `index` still asks for a pick. A Construct input with no pick is filled by the
/// saved reference the dialog submits for it (`feature_commands` reads it from `extra` under the
/// input's key), so a reference that no selection chip can show does not ask for one (#28024).
fn input_needs_pick(d: &Dialog, index: usize) -> bool {
    let Some(input) = d.inputs.get(index) else { return false };
    if !input.items.is_empty() || crate::dialogs_move::optional_pivot(&d.kind, index) {
        return false;
    }
    // A list parameter takes everything picked: `feature_commands` never falls back for it.
    if input.multi {
        return true;
    }
    let Kind::Construct { keys, .. } = &d.kind else { return true };
    !keys.get(index).is_some_and(|key| d.extra.contains_key(*key))
}

/// The hint a right-click shows while `input` is empty and needed.
fn pick_first(input: &SelInput) -> String {
    tr!("dialog.right_click_pick", input = tr(input.label))
}

/// Close the dialog without applying it (Esc, Cancel). An edit puts the timeline marker back.
pub fn cancel(app: &mut SolveApp) {
    if let Some(mut d) = app.dialog.take() {
        if let Kind::Appearance(k) = &mut d.kind {
            crate::dialogs_appearance::cancelled(app, k);
        }
        if let Kind::TsplineEdit(e) = &d.kind {
            let _ = crate::tspline_edit::cancelled(app, e);
        }
        app.dialog = Some(d);
    }
    app.prepared_edit_starts.remove(&app.session.uid);
    app.session.cancel_prepared_edit_start();
    app.session.feature_edit_sketch = None;
    if let Some(pending) = &mut app.pending_feature_edit {
        pending.cancel();
    }
    if app.applying.take().is_some() {
        crate::operations::ended(app, "apply", crate::operations::Outcome::Cancelled);
    }
    crate::command_sketch::closed(app, false);
    if let Some(mut d) = app.dialog.take() {
        crate::dialogs_motion::closed(app, &mut d, false);
        if let Kind::InsertDrawing(p) = &d.kind {
            crate::dialogs_insert_drawing::cancel_open(app, p);
        }
        if let Kind::Text(k) = &mut d.kind {
            crate::sketch_text::closed(app, k, false);
        }
        app.dialog = Some(d);
    }
    if let Some(mut d) = app.dialog.take() {
        if let Some((_, marker)) = d.editing {
            restore_editing(app, marker);
        } else {
            d.restore_preselection(&mut app.session);
        }
    }
    app.editing_state = None;
}

pub(crate) fn restore_editing(app: &mut SolveApp, marker: Option<usize>) {
    if let Some(state) = app.editing_state.take() {
        if let Err(error) = app.session.restore_editor(&state.source, state.original) {
            app.set_status(error.to_string(), true);
        }
    } else {
        let _ = roll_marker(app, marker);
    }
}

/// Temporary rollback used by an editor is view state. Preserve both history stacks,
/// including redo and a history already at the undo limit.
pub(crate) fn roll_marker(app: &mut SolveApp, marker: Option<usize>) -> Result<(), String> {
    let undo = std::mem::take(&mut app.session.undo);
    let redo = std::mem::take(&mut app.session.redo);
    let selection = std::mem::take(&mut app.session.selection);
    let result = app.run("timeline.roll_to", marker.map(|m| json!({"position":m})).unwrap_or_else(|| json!({})));
    app.session.undo = undo;
    app.session.redo = redo;
    app.session.selection = selection;
    result.map(|_| ())
}

/// The pick input an extent of To Object adds (a face, vertex or point to go to).
pub(crate) const TO_OBJECT: &str = "To Object";
/// `Dialog::extra` key: an edited Revolve's To Object shown as a point, and the `to` that keeps it.
const REVOLVE_TO_FACE: &str = "revolve_to_face";
const FROM_OBJECT: &str = "From Object";
/// The pick input the second side of Two Sides adds when its extent is To Object.
pub(crate) const TO_OBJECT2: &str = "ui.extrude_to_object_2";

pub(crate) fn object_on(inputs: &[SelInput], label: &str) -> bool {
    inputs.iter().any(|i| i.label == label)
}

pub(crate) fn to_object_on(inputs: &[SelInput]) -> bool {
    inputs.iter().any(|i| i.label == TO_OBJECT)
}

/// Values and geometry belonging to inactive modes live only for this editing session.
#[derive(Clone, Debug, Default)]
pub(crate) struct ModeDrafts {
    picks: std::collections::BTreeMap<&'static str, SelInput>,
    extend_to_face: Option<Value>,
    second_to_object: bool,
    /// The Start offset while Profile Plane hides it (or Profile Plane's own while it is shown).
    start_offset: String,
    /// Path Pattern: the length of the Distance Type not shown (a pitch or an extent).
    path_length_other: Option<String>,
    /// Coil: the height of the measure not shown (centre line or overall).
    coil_height_other: Option<String>,
    pub(crate) surface_directions: [Option<usize>; 2],
    fillet_stations: Vec<crate::tool_form::draft_id::DraftId>,
}

impl ModeDrafts {
    /// Switch the active pick role in place while preserving both modes' complete selection state.
    pub(crate) fn replace_pick(&mut self, input: &mut SelInput, label: &'static str, accept: selection::Accept) {
        if input.label != label {
            let next = self.picks.remove(label).unwrap_or_else(|| SelInput::new(label, accept, input.multi));
            let previous = std::mem::replace(input, next);
            self.picks.insert(previous.label, previous);
        }
    }

    pub(crate) fn pick(&mut self, inputs: &mut Vec<SelInput>, active: &mut usize, label: &'static str, accept: selection::Accept, on: bool) {
        let at = inputs.iter().position(|row| row.label == label);
        if !on && let Some(at) = at {
            let removed = inputs.remove(at);
            self.picks.insert(label, removed);
            if *active > at {
                *active -= 1;
            }
            *active = (*active).min(inputs.len().saturating_sub(1));
        } else if on && at.is_none() {
            set_object_accepting(inputs, active, label, accept, true);
            if let Some(saved) = self.picks.remove(label) {
                inputs[*active] = saved;
            }
        }
    }

    /// As [`ModeDrafts::pick`], but an input shown with no draft is `fresh()` (its tip, its
    /// places), not a plain one.
    pub(crate) fn pick_as(
        &mut self,
        inputs: &mut Vec<SelInput>,
        active: &mut usize,
        label: &'static str,
        fresh: impl FnOnce() -> SelInput,
        on: bool,
    ) {
        if on && !object_on(inputs, label) && !self.picks.contains_key(label) {
            let input = fresh();
            let accept = input.accept;
            self.picks.insert(label, input);
            self.pick(inputs, active, label, accept, on);
        } else {
            let accept = inputs.iter().find(|i| i.label == label).map_or(FACES, |i| i.accept);
            self.pick(inputs, active, label, accept, on);
        }
    }

    pub(crate) fn object(&mut self, inputs: &mut Vec<SelInput>, active: &mut usize, label: &'static str, on: bool) {
        self.pick(inputs, active, label, FACES | selection::VERTICES | selection::SNAP_POINTS, on);
    }
}

/// Add or remove the To Object input; the active input moves to it when it is added.
pub(crate) fn set_to_object(inputs: &mut Vec<SelInput>, active: &mut usize, on: bool) {
    set_object(inputs, active, TO_OBJECT, on);
}

/// A personal preset remembers the extent mode, never its destination geometry.
pub(crate) fn preset_to_object(d: &mut Dialog, on: bool) {
    d.mode_drafts.picks.remove(TO_OBJECT);
    d.mode_drafts.extend_to_face = None;
    set_to_object(&mut d.inputs, &mut d.active, on);
    if let Some(input) = d.inputs.iter_mut().find(|input| input.label == TO_OBJECT) {
        input.items.clear();
    }
}

/// A To or From Object input takes a face, a body vertex or a snap point: the end or middle of a
/// sketch line or an edge, or a hole's centre, as Move's points do (#17394). The command takes
/// any point there.
pub(crate) fn set_object(inputs: &mut Vec<SelInput>, active: &mut usize, label: &'static str, on: bool) {
    set_object_accepting(inputs, active, label, FACES | selection::VERTICES | selection::SNAP_POINTS, on);
}

/// Add or remove the pick input `label` accepting `accept`; the active input moves to it when it
/// is added. The control that calls this reveals it ([`crate::tool_form::Field::reveals`]), and the
/// host presents it right under that control ([`PickSlots`]).
pub(crate) fn set_object_accepting(inputs: &mut Vec<SelInput>, active: &mut usize, label: &'static str, accept: selection::Accept, on: bool) {
    if on && !object_on(inputs, label) {
        // Before Target Bodies, which stays last.
        let at = inputs.iter().position(|i| i.label == targets::TARGETS).unwrap_or(inputs.len());
        inputs.insert(at, SelInput::new(label, accept, false).follows_control());
        *active = at;
    } else if on && let Some(input) = inputs.iter_mut().find(|i| i.label == label) {
        // One a reopened feature filled in goes under its control as well.
        input.follows_control = true;
    } else if let Some(at) = inputs.iter().position(|i| i.label == label)
        && !on
    {
        inputs.remove(at);
        // The active input stays the same one when an earlier input goes; the removed one's
        // place goes to the input after it (or the last).
        if *active > at {
            *active -= 1;
        }
        *active = (*active).min(inputs.len().saturating_sub(1));
    }
}

const PATTERN_REFERENCE_LABELS: [&str; 2] = ["ui.pattern_reference_1", "ui.pattern_reference_2"];
const PATTERN_REFERENCES: [&str; 2] = ["reference1", "reference2"];
const PATTERN_OFFSETS: [&str; 2] = ["offset1", "offset2"];
const PATTERN_REFERENCE_TIP: &str = "ui.pattern_reference_tip";

fn set_pattern_reference(d: &mut Dialog, direction: usize, on: bool) {
    let previous = d.pattern_reference_input(direction);
    set_object_accepting(&mut d.inputs, &mut d.active, PATTERN_REFERENCE_LABELS[direction], EDGES | PLANAR_FACES | PLANES, on);
    if on {
        if let Some(input) = d.pattern_reference_input(direction).and_then(|index| d.inputs.get_mut(index)) {
            input.tip = Some(PATTERN_REFERENCE_TIP);
        }
        d.pattern_skip_selecting = false;
        d.awaiting_pick = true;
    } else {
        d.extra.remove(PATTERN_REFERENCES[direction]);
        d.extra.remove(PATTERN_OFFSETS[direction]);
        if previous.is_some() {
            d.awaiting_pick = false;
        }
    }
    d.pick_refused = None;
}

/// Whether `text` is a plain zero, with or without a unit (`0`, `0 mm`, `0.0in`): no parameter
/// or expression a later change could make non-zero.
pub(crate) fn literal_zero(text: &str) -> bool {
    let number = text.trim().trim_end_matches(|c: char| c.is_ascii_alphabetic()).trim();
    number.trim_start_matches('(').trim_end_matches(')').trim().parse::<f64>().is_ok_and(|v| v == 0.0)
}

/// Combine's pick input for the tool faces a cut's offset moves.
pub(crate) const COMBINE_OFFSET_FACES: &str = "ui.combine_offset_faces";

/// Show Combine's Offset Faces input while a cut moves picked faces only, and remove it (with its
/// picks) otherwise. Showing it makes it the active input: the next picks are faces.
pub(crate) fn set_combine_offset_faces(inputs: &mut Vec<SelInput>, active: &mut usize, on: bool) {
    let at = inputs.iter().position(|i| i.label == COMBINE_OFFSET_FACES);
    match (at, on) {
        (None, true) => {
            inputs.push(SelInput::new(COMBINE_OFFSET_FACES, FACES, true).follows_control());
            *active = inputs.len() - 1;
        }
        (Some(at), false) => {
            inputs.remove(at);
            if *active >= at {
                *active = (*active).saturating_sub(1).min(inputs.len().saturating_sub(1));
            }
        }
        _ => {}
    }
}

/// What an empty pick field says instead of Select: Target Bodies say All ([`targets::empty_prompt`]).
pub(crate) fn empty_field_prompt(d: &Dialog, inp: &SelInput) -> Option<&'static str> {
    if inp.label == "Edges" { Some(tr!("Select edges")) } else { targets::empty_prompt(d, inp) }
}

/// The plane an extrude's picked profiles lie in: the first pick's sketch plane (a profile's or a
/// thin extrude's curve's), or its planar face.
pub(crate) fn profile_plane(s: &Session, first: &Sel) -> Option<cad_values::Plane> {
    let st = crate::open_meshing::session_world(s);
    match first {
        Sel::Profile { sketch, .. } => st.sketch(*sketch).map(|ss| ss.plane),
        // A thin extrude's curve: its sketch's plane (no sketch named: the active one's).
        Sel::SketchCurve { sketch, .. } => st.sketch(sketch.or(s.active_sketch)?).map(|ss| ss.plane),
        Sel::Face { body, index, .. } => st.body(body)?.body.planar_face(*index),
        _ => None,
    }
}

/// Is a pick an object to extrude to from profiles in `reference` (not one more profile)? A face
/// is unless it is planar and in that plane; a vertex or a place is unless it lies in it.
fn object_target(s: &Session, reference: &cad_values::Plane, sel: &Sel) -> bool {
    const TOLERANCE: f64 = 1e-6;
    match sel {
        Sel::Face { body, index, .. } => {
            let st = crate::open_meshing::session_world(s);
            let Some(b) = st.body(body) else { return false };
            b.body
                .planar_face(*index)
                .is_none_or(|face| reference.normal().dot(face.normal()).abs() < 1.0 - 1e-9 || reference.height(face.origin).abs() > TOLERANCE)
        }
        Sel::Vertex { point, .. } => reference.height(*point).abs() > TOLERANCE,
        // Any plane but the profiles' own: one of its points is off their plane.
        Sel::Plane { name, feature } => plane_of_pick(s, name, *feature).is_some_and(|plane| {
            [plane.origin, plane.origin + plane.x, plane.origin + plane.y].iter().any(|p| reference.height(*p).abs() > TOLERANCE)
        }),
        Sel::ConstructionPoint { name, feature } => point_of_pick(s, name, *feature).is_some_and(|point| reference.height(point).abs() > TOLERANCE),
        Sel::ExternalSketchPoint { sketch, id } => {
            sketch_point_of_pick(s, *sketch, id).is_some_and(|point| reference.height(point).abs() > TOLERANCE)
        }
        _ => false,
    }
}

/// The picked To Object place.
pub(crate) fn to_object_point(inputs: &[SelInput]) -> Option<Value> {
    object_point(inputs, TO_OBJECT)
}

/// A To or From Object pick as its command parameter: a point, or a plane, construction point or
/// another sketch's point the extrude follows (#8527, #29553).
pub(crate) fn object_point(inputs: &[SelInput], label: &str) -> Option<Value> {
    inputs.iter().find(|i| i.label == label)?.items.first().and_then(|x| match x {
        Sel::Face { point, .. } | Sel::Vertex { point, .. } | Sel::Edge { point, .. } => Some(pt(*point)),
        Sel::Plane { name, feature } => Some(json!({"plane": Sel::pick_key(name, *feature)})),
        Sel::ConstructionPoint { name, feature } => Some(json!({"construct_point": Sel::pick_key(name, *feature)})),
        Sel::ExternalSketchPoint { sketch, id } => Some(json!({"sketch": sketch, "point": id})),
        _ => None,
    })
}

/// A To or From Object pick (Extrude, Hole) of the end of another sketch's curve, which the
/// curve woke, as that sketch's point: saved as `{sketch, point}`, the feature follows it when
/// the sketch changes (#29553). Made when the pick is, so a place saved before stays a place
/// until something is picked. A curve's middle or centre stays the place it was picked.
pub(crate) fn followed_pick(app: &SolveApp, sel: Sel) -> Sel {
    use solidcraft_engine::snap::SnapKind;
    let Sel::Vertex { body, point } = &sel else { return sel };
    let object = app.dialog.as_ref().is_some_and(|d| {
        d.active_input().is_some_and(|i| match d.kind {
            Kind::Extrude { .. } => [TO_OBJECT, FROM_OBJECT, TO_OBJECT2].contains(&i.label),
            Kind::Hole { .. } => i.label == TO_OBJECT,
            _ => false,
        })
    });
    if object
        && body.is_empty()
        && let Some((Sel::ExternalSketchCurve { sketch, id: curve }, snap)) = crate::snap_wake::snapped(app, *point)
        && matches!(snap.kind, SnapKind::End | SnapKind::Vertex)
        && let Some(id) = curve_point_at(app, *sketch, curve, *point)
    {
        return Sel::ExternalSketchPoint { sketch: *sketch, id };
    }
    sel
}

/// The point of `curve` (in another sketch) at `at`: the curve's own end there (the nearer one
/// when both are), even where another point of the sketch lies at the same place; else any
/// point of the sketch there.
fn curve_point_at(app: &SolveApp, sketch: u64, curve: &str, at: Vec3) -> Option<String> {
    let end = || {
        let st = app.session.world_state().ok()?;
        let ss = st.sketch(sketch)?;
        let tol = 1e-6 * (1.0 + at.len());
        let (a, b) = ss.sketch.curves.get(ss.sketch.curve_index(curve)?)?.kind.ends()?;
        [a, b]
            .into_iter()
            .filter_map(|i| Some((i, ss.plane.to_world(ss.sketch.point(i)?).dist(at))))
            .filter(|(_, d)| *d <= tol)
            .min_by(|x, y| x.1.total_cmp(&y.1))
            .and_then(|(i, _)| ss.sketch.points.get(i))
            .map(|p| p.id.clone())
    };
    end().or_else(|| sketch_point_at(app, sketch, at))
}

/// Where another sketch's point `id` is now, in the world.
fn sketch_point_of_pick(s: &Session, sketch: u64, id: &str) -> Option<Vec3> {
    solidcraft_engine::doc::construct::sketch_point_position(&crate::open_meshing::session_world(s), sketch, id)
}

/// Where a To or From Object pick lies, for the window's arrow (#8527).
pub(crate) enum ObjectPlace {
    /// A place on the model, a free point or a construction point.
    Point(Vec3),
    /// An origin or construction plane.
    Plane(cad_values::Plane),
}

/// [`ObjectPlace`] of the pick in the input `label`, where it is shown.
pub(crate) fn object_place(s: &Session, inputs: &[SelInput], label: &str) -> Option<ObjectPlace> {
    match inputs.iter().find(|i| i.label == label)?.items.first()? {
        Sel::Face { point, .. } | Sel::Vertex { point, .. } | Sel::Edge { point, .. } => Some(ObjectPlace::Point(*point)),
        Sel::ConstructionPoint { name, feature } => point_of_pick(s, name, *feature).map(ObjectPlace::Point),
        Sel::ExternalSketchPoint { sketch, id } => sketch_point_of_pick(s, *sketch, id).map(ObjectPlace::Point),
        Sel::Plane { name, feature } => plane_of_pick(s, name, *feature).map(ObjectPlace::Plane),
        _ => None,
    }
}

/// The pick that stands for a stored To / From Object reference (#8527): an origin or
/// construction plane, a construction point, or another sketch's point (#29553). `None` for one
/// the dialog does not offer.
fn reference_pick(s: &Session, r: &solidcraft_engine::doc::ObjectRef) -> Option<Sel> {
    use solidcraft_engine::doc::{PlaneRef, construct::GeoRef};
    match &r.0 {
        GeoRef::Plane { plane: PlaneRef::Origin { name } } => Some(Sel::Plane { name: name.clone(), feature: None }),
        // A part's origin plane, by the key the view picks it by (`o:2/origin/XY`).
        GeoRef::Plane { plane: PlaneRef::Datum { datum } } => Some(Sel::Plane { name: datum.key(), feature: None }),
        GeoRef::Plane { plane: PlaneRef::Construction { feature, .. } } => {
            s.doc.feature(feature.0).map(|f| Sel::Plane { name: f.name.clone(), feature: Some(f.id) })
        }
        // A point that is gone stays the reference until another is picked (#28953).
        GeoRef::ConstructPoint { feature } => construction_pick(s, feature.0, gone_point),
        GeoRef::SketchPoint { sketch, point } => Some(Sel::ExternalSketchPoint { sketch: *sketch, id: point.clone() }),
        _ => None,
    }
}

/// The `to` that sends a Revolve's stored To Object reference `r` back unchanged (it is shown as
/// the point `shown`): a planar face's plane as `face`. Any other reference is sent as its point,
/// and the redefine puts the stored reference back for that same point (`timeline.redefine`).
fn kept_revolve_to(r: &solidcraft_engine::doc::ObjectRef, shown: Vec3) -> Option<Value> {
    use solidcraft_engine::doc::{PlaneRef, construct::GeoRef};
    matches!(r.0, GeoRef::Plane { plane: PlaneRef::Face { .. } }).then(|| json!({"face": pt(shown)}))
}

/// A To Object input filled from a stored place (editing).
fn with_to_object(d: &mut Dialog, s: &Session, to: Option<Vec3>) {
    with_object(d, s, TO_OBJECT, to);
}

fn with_object(d: &mut Dialog, s: &Session, label: &'static str, to: Option<Vec3>) {
    if let Some(p) = to {
        set_object(&mut d.inputs, &mut d.active, label, true);
        if let Some(inp) = d.inputs.iter_mut().find(|i| i.label == label) {
            inp.items = vec![face_sel(s, p).unwrap_or(Sel::Vertex { body: String::new(), point: p })];
        }
    }
}

/// A choice row stored in the dialog's extra parameters as `key: value` (the first choice, the
/// command's default, is stored as no key at all).
fn extra_choice(
    host: &mut impl tool_body::ToolBody,
    extra: &mut serde_json::Map<String, Value>,
    label: &str,
    id: &str,
    key: &str,
    choices: &[(&str, &str)],
) -> usize {
    let cur = extra.get(key).and_then(Value::as_str).and_then(|v| choices.iter().position(|(_, x)| *x == v)).unwrap_or(0);
    let mut i = cur;
    let labels: Vec<&str> = choices.iter().map(|(l, _)| *l).collect();
    tool_body::render(host, [crate::tool_form::Field::choice(id, label, &mut i, &labels)]);
    if i != cur {
        match choices.get(i) {
            Some((_, v)) if i > 0 => {
                extra.insert(key.into(), json!(v));
            }
            _ => {
                extra.remove(key);
            }
        }
    }
    i
}

/// A spline fillet's control radii after the start radius, as expressions. A dialog without a
/// spline yet gets a cubic one of two spans, all its control radii `radius`.
pub(crate) fn spline_radii(extra: &mut serde_json::Map<String, Value>, radius: &str) -> Vec<String> {
    let radii: Vec<String> = extra
        .get("radii")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| match r {
            Value::String(x) => Some(x.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .collect();
    let knots = extra.get("knots").and_then(Value::as_array).map_or(0, Vec::len);
    // All control radii (the start radius and these) plus the degree (1…3) plus one.
    if !radii.is_empty() && (radii.len() + 3..=radii.len() + 5).contains(&knots) {
        return radii;
    }
    extra.insert("knots".into(), json!([0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0]));
    vec![radius.to_string(); 4]
}

/// A variable fillet's middle radii as (position, radius expression).
fn mid_points(extra: &serde_json::Map<String, Value>) -> Vec<(f64, String)> {
    extra
        .get("mid")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let t = m.get(0)?.as_f64()?;
            let r = match m.get(1)? {
                Value::String(x) => x.clone(),
                Value::Number(n) => n.to_string(),
                _ => return None,
            };
            Some((t, r))
        })
        .collect()
}

pub(crate) const CHAMFER_TYPES: [&str; 3] = ["Equal Distance", "Two Distances", "Distance and Angle"];

/// A new Fillet or Chamfer dialog's values.
fn fillet_kind(size: &str, chamfer: bool) -> Kind {
    Kind::Fillet { radius: size.into(), chamfer, chain: true, ctype: 0, distance2: size.into(), angle: "45 deg".into(), flip: false, setback: None }
}

/// A length field's first text: `number` in the design's units, with the unit written out so the
/// field shows it as the other dialogs show theirs ("20 mm", "20 in"). OK makes the size the bare
/// number would.
pub(crate) fn length_default(s: &Session, number: &str) -> String {
    crate::length_input::in_design_unit(&s.doc, number)
}

/// The distance a new Extrude dialog opens with (`extrude_start`): 10 mm, shown in the design's
/// unit snapped to a round number of it (#7407), unless the preference asks for the last new
/// extrude's distance or a typed one. A custom value may be zero so the dialog starts ready to
/// drag or type from zero (#32393); a value that isn't a usable length (none remembered yet, a
/// custom entry that doesn't read) gives the 10 mm.
pub(crate) fn extrude_start_distance(app: &SolveApp) -> String {
    use crate::prefs::ExtrudeStart;
    let p = &app.preferences;
    let chosen = match p.extrude_start {
        ExtrudeStart::Fixed => None,
        ExtrudeStart::LastUsed => Some(p.extrude_last_distance.trim()).filter(|text| usable_extrude_distance(app, text).is_some()),
        ExtrudeStart::Custom => Some(p.extrude_custom_distance.trim()).filter(|text| usable_custom_extrude_distance(app, text).is_some()),
    };
    match chosen {
        Some(text) => text.to_string(),
        None => crate::length_input::default(&app.session.doc, "10"),
    }
}

/// `text` as a length in mm, when it is a finite length a Custom extrude start can open at
/// (zero allowed, so users can drag or type from zero while confirm still refuses zero thickness).
fn usable_custom_extrude_distance(app: &SolveApp, text: &str) -> Option<f64> {
    let v = app.session.doc.eval(text, ValueKind::Length).ok()?;
    v.is_finite().then_some(v)
}

/// `text` as a length in mm, when it is one a remembered extrude can start at (finite, not zero).
fn usable_extrude_distance(app: &SolveApp, text: &str) -> Option<f64> {
    usable_custom_extrude_distance(app, text).filter(|v| v.abs() > 1e-9)
}

/// The distance a new (not edited) extrude was applied with, in mm, for `extrude_start`
/// `last_used`; none where its extent isn't a plain distance (Through All, To Object).
pub(crate) fn remembered_extrude_distance(app: &SolveApp, d: &Dialog) -> Option<String> {
    let Kind::Extrude { distance, all, .. } = &d.kind else { return None };
    if d.editing.is_some() || *all || to_object_on(&d.inputs) {
        return None;
    }
    usable_extrude_distance(app, distance).map(|v| format!("{v} mm"))
}

/// A new Solid Fillet's radius: the last new Fillet applied this session, or the size the tool
/// ships with (2 mm) shown in the design's unit. A radius is bound by the faces beside its edges,
/// and the number read in the design's unit ("2 in" = 50.8 mm) never fits the part (#12418). The
/// preference keeps the old default when nothing has been applied yet.
fn fillet_radius_default(app: &SolveApp) -> String {
    if let Some(text) = usable_fillet_radius(app, app.last_fillet_radius.trim()) {
        return text;
    }
    if app.preferences.fillet_legacy_radius {
        crate::length_input::in_design_unit(&app.session.doc, "2")
    } else {
        crate::length_input::shown(&app.session.doc, 2.0)
    }
}

/// `text` as a length a new Fillet can start at (finite, greater than zero).
fn usable_fillet_radius(app: &SolveApp, text: &str) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    let v = app.session.doc.eval(text, ValueKind::Length).ok()?;
    (v.is_finite() && v > 1e-9).then_some(text.to_string())
}

/// The radius a new (not edited) constant Fillet, at Tangent (G1) or Curvature (G2), was applied
/// with, for the next new Fillet. The field keeps what was typed through every type switch, so
/// another type's size (a chord, two distances) is what was typed for that type, not a radius.
fn remembered_fillet_radius(app: &SolveApp, d: &Dialog) -> Option<String> {
    let Kind::Fillet { radius, chamfer, .. } = &d.kind else { return None };
    if d.editing.is_some() || *chamfer {
        return None;
    }
    let round = d.extra.get("type").and_then(Value::as_str).is_none_or(|kind| matches!(kind, "constant" | "curvature" | "g2"));
    if !round {
        return None;
    }
    usable_fillet_radius(app, radius)
}

/// A feature's length as its edit field shows it. A bare number is kept in millimetres: where the
/// design reads bare numbers in another unit, the field says "mm" (as the configuration table
/// does), so OK keeps the size. Anything else shows as stored.
pub(crate) fn stored_length(s: &Session, e: &str) -> String {
    if s.doc.with_design_unit(e, ValueKind::Length) == e { e.to_string() } else { format!("{} mm", e.trim()) }
}

/// A Cylinder's or Sphere's size as its edit field shows it (#6609): a radius worked out from a
/// diameter, `(D) / 2`, shows as the diameter it was made with, so OK sends that diameter and
/// keeps the radius. A bare number in `D` (kept before #779) is in the design's units, as any
/// bare number inside an expression is, so it shows with that unit written out. Any other radius
/// shows as stored, on Radius.
fn round_size(s: &Session, radius: &str) -> (&'static str, String) {
    use solidcraft_engine::doc::expr::is_bare_number;
    match crate::length_input::diameter_of(radius) {
        Some(diameter) if is_bare_number(diameter) => ("diameter", crate::length_input::in_design_unit(&s.doc, diameter)),
        Some(diameter) => ("diameter", diameter.to_string()),
        None => ("radius", stored_length(s, radius)),
    }
}

/// A stored value as its edit field shows it (#1936): a bare number is written with the unit the
/// engine reads it in, "2" as "2 mm" for a length and "5" as "5 deg" for an angle, so the field
/// and the on-canvas tag name the unit as the other dialogs do. The number keeps its stored text.
/// Counts, units already written, parameter names, expressions and empty text show as stored.
pub(crate) fn shown_expr(e: &str, kind: ValueKind) -> String {
    let unit = match kind {
        ValueKind::Length => "mm",
        ValueKind::Angle => "deg",
        _ => return e.to_string(),
    };
    if solidcraft_engine::doc::expr::is_bare_number(e) { format!("{} {unit}", e.trim()) } else { e.to_string() }
}

fn hole_defaults(s: &Session) -> Kind {
    Kind::Hole {
        diameter: length_default(s, "5"),
        depth: length_default(s, "10"),
        kind: 0,
        cb_diameter: length_default(s, "9"),
        cb_depth: length_default(s, "3"),
        cs_diameter: length_default(s, "10"),
        cs_angle: "90 deg".into(),
        // The far seat's sizes in the design's units, as the near seat's (#17908).
        opts: HoleOpts { head: 1, far_diameter: length_default(s, "10"), far_depth: length_default(s, "3"), ..HoleOpts::default() },
    }
}

/// Start a sketch on a picked plane or planar face and turn the view to face it.
pub fn start_sketch(app: &mut SolveApp, sel: &Sel) -> Result<(), String> {
    start_sketch_in_view(app, sel, None)
}

/// A pen stroke belongs to the view it was pressed in, even before that view takes focus.
pub(crate) fn start_sketch_in_view(app: &mut SolveApp, sel: &Sel, view: Option<u64>) -> Result<(), String> {
    let mut params = match sel {
        Sel::Plane { name, feature } => json!({ "plane": shown_origin_plane(app, name).unwrap_or_else(|| json!(Sel::pick_key(name, *feature))) }),
        Sel::Face { .. } => json!({
            "plane": crate::sketch_attachment_ui::face_plane(app, sel).ok_or("Selected face placement no longer exists")?,
            "activate_part": app.preferences.sketch_face_activates_part,
        }),
        _ => return Err("Select an origin plane, construction plane or planar body face".into()),
    };
    if let Sel::Plane { name, .. } = sel
        && let Some(flip) = flip_toward_viewer(app, name)
    {
        params["flip"] = json!(flip);
    }
    if let Some(view) = view {
        params["view"] = json!(view);
    }
    let before = app.settled_cam();
    app.run("sketch.create", params).map_err(|error| crate::friendly_error("sketch.create", &error))?;
    let turned = app.look_at_opened_sketch(before);
    // On a face: look at the picked point, not the plane's origin (a corner of the face),
    // which left the face filling the view off-centre like a big square.
    if turned
        && let Sel::Face { point, .. } = sel
        && let Some(view) = app.session.sketching_view
    {
        let _ = crate::documents::with_sketch_camera(app, view, |app| {
            let mut to = app.settled_cam();
            to.target = *point;
            app.sketch_camera_target = Some(to);
            app.animate_to(to);
            if let Some(pre) = &mut app.pre_sketch_cam {
                pre.facing = to;
            }
        });
    }
    Ok(())
}

/// A new sketch on origin or construction plane `name` faces the viewer: when the camera is
/// behind the plane's normal, the in-plane axis to turn the plane about (`"x"` or `"y"`), chosen
/// so the sketch's y axis stays as upright on screen as it can (x then runs to the right).
fn flip_toward_viewer(app: &SolveApp, name: &str) -> Option<&'static str> {
    let plane = plane_by_name(&app.session, name)?;
    let n = plane.normal();
    // Where the eye is: in perspective its position, in orthographic only its direction counts.
    let side = if app.cam.fov > 0.0 { (app.cam.eye() - plane.origin).dot(n) } else { app.cam.basis().2.dot(n) };
    if side >= -1e-9 {
        return None;
    }
    let up = app.cam.up_dir();
    Some(if plane.y.dot(up) > 1e-9 { "y" } else { "x" })
}

/// The origin plane `name` as the viewport and the browser show it and the user picks it: the
/// design's, in the world, written out for a command authored in the active component's frame
/// (`sketch.create`, `construct.plane.offset`, `solid.mirror`), which puts it into that frame
/// once. By name it would be the component's own plane, and once that component has moved (a
/// stood-up import is turned a quarter about X) its XY is the world's XZ: the sketch, mirror or
/// offset plane would use the wrong frame. `None` while the component sits at the origin (the
/// name says the same) or for a construction plane.
fn shown_origin_plane(app: &SolveApp, name: &str) -> Option<Value> {
    shown_origin_plane_for(app, name, app.session.active_component)
}

fn shown_origin_plane_for(app: &SolveApp, name: &str, component: u64) -> Option<Value> {
    // A construction feature named exactly like a datum item keeps its precedence, the order every
    // other resolver pins: the datum branch only runs when no feature carries the name.
    if app.session.doc.find_feature(name).is_none()
        && let Some((path, item)) = solidcraft_engine::origins::item(name)
    {
        let target = if component == app.session.active_component {
            app.session.active_occurrence_path.clone().unwrap_or_else(|| app.session.doc.first_path(component))
        } else {
            app.session.doc.first_path(component)
        };
        if path == target {
            return Some(json!(item));
        }
    }
    let p = cad_values::Plane::named(name)?;
    if app.session.doc.find_feature(name).is_some() || solidcraft_engine::doc::is_identity(&feature_frame(&app.session, component)) {
        return None;
    }
    Some(json!({"origin": [0.0, 0.0, 0.0], "x_dir": pt(p.x), "y_dir": pt(p.y)}))
}

/// The world place of a construction point by name, where it is shown.
fn point_by_name(s: &Session, name: &str) -> Option<Vec3> {
    crate::open_meshing::session_world(s).construct.iter().find(|c| c.name == name).and_then(|c| match &c.geom {
        solidcraft_engine::doc::construct::ConstructGeom::Point(p) => Some(*p),
        _ => None,
    })
}

/// The world plane of an origin plane or a construction plane by name, where it is shown.
pub(crate) fn plane_by_name(s: &Session, name: &str) -> Option<cad_values::Plane> {
    // A legacy construction plane can share an origin alias such as Top. The selected
    // feature keeps its own plane; aliases are only a fallback when no feature has the name.
    if let Some(p) = cad_values::Plane::named(name).filter(|_| s.doc.find_feature(name).is_none()) {
        return Some(p);
    }
    let st = crate::open_meshing::session_world(s);
    st.construct
        .iter()
        .find(|c| c.name == name)
        .and_then(|c| match &c.geom {
            solidcraft_engine::doc::construct::ConstructGeom::Plane(pl) => Some(*pl),
            _ => None,
        })
        // With occurrences the world state leaves construction geometry out; the viewport's
        // planes are evaluated in place.
        .or_else(|| solidcraft_engine::view::construction_planes(s).into_iter().find(|(_, n, _)| n == name).map(|(_, _, pl)| pl))
        // A component origin item key (`o:2/origin/XY`) last: a feature of the same name wins —
        // the lookup case-insensitive, as `find_feature` answers, so a case-only spelling of a
        // feature's name is still the feature's (#7313 review) — and a datum follows the
        // browser's eyes: a disabled Origin folder's plane is not offered here (the
        // command-side resolvers keep taking it, for saved references).
        .or_else(|| if s.doc.find_feature(name).is_none() && s.construction_visible(name) { s.origin_plane(name) } else { None })
}

/// Animate the camera to look straight at the active sketch plane.
pub fn look_at_sketch(app: &mut SolveApp) {
    look_at_sketch_from(app, false);
}

/// Look At asked for by the user (Ctrl+8, the Look At buttons): like [`look_at_sketch`], and
/// from the sketch's other side when the view already faces it (#1886).
pub fn look_at_sketch_again(app: &mut SolveApp) {
    look_at_sketch_from(app, true);
}

fn look_at_sketch_from(app: &mut SolveApp, again: bool) {
    let st = crate::open_meshing::session_world(&app.session);
    if let Some(ss) = app.session.active_sketch.and_then(|id| st.sketch(id)) {
        let n = facing(app, ss.plane.normal(), again);
        let to = square_sketch_axes(app.cam.looking_from(n), ss.plane.x, ss.plane.y);
        if again {
            let bounds = ss.sketch.bounds().map(|(lo, hi)| {
                let mut bounds = Aabb3::default();
                for point in [lo, hi, cad_values::Vec2::new(lo.x, hi.y), cad_values::Vec2::new(hi.x, lo.y)] {
                    bounds.add(ss.plane.to_world(point));
                }
                bounds
            });
            let mut to = to;
            to.target = bounds.as_ref().map_or(ss.plane.origin, Aabb3::center);
            if let (Some(layout), Ok(usable)) = (app.viewport.layout.as_ref(), crate::shell::host_usable(app))
                && let Some(centred) = crate::viewport_layout::centre_host_camera(to, bounds.as_ref(), layout, &usable, app.view_fov())
            {
                to = centred;
            }
            app.animate_to(to);
        } else {
            app.animate_to(onto_sketch(to, ss));
        }
    }
}

/// Orient the camera so the sketch's x axis runs right and its y axis is as upright as it can
/// be (#9029). Facing the plane alone left a sketch on a turned component tilted on screen.
/// Along world up/down, yaw turns the image (roll stays 0, as Top/Bottom views do); elsewhere
/// roll squares the axes.
pub(crate) fn square_sketch_axes(mut cam: solidcraft_viewport::Camera, sketch_x: Vec3, sketch_y: Vec3) -> solidcraft_viewport::Camera {
    let b = cam.back();
    let in_view = |v: Vec3| v - b * v.dot(b);
    let Some(mut x) = in_view(sketch_x).normalized() else {
        return cam;
    };
    // Prefer the sense of x that keeps sketch y pointing up on screen.
    if in_view(sketch_y).dot(b.cross(x)) < 0.0 {
        x = -x;
    }
    if b.dot(cam.up_dir()).abs() > 0.999 {
        // Looking straight up or down: yaw alone turns the image about the view.
        let framed = cam.to_frame(x);
        let yaw = if b.dot(cam.up_dir()) > 0.0 { (-framed.y).det_atan2(framed.x) } else { framed.y.det_atan2(framed.x) };
        if yaw.is_finite() {
            cam.yaw = yaw;
            cam.roll = 0.0;
        }
        return cam;
    }
    let (right, up, _) = cam.basis();
    let roll = x.dot(up).det_atan2(x.dot(right));
    if roll.is_finite() {
        cam.roll = roll;
    }
    cam
}

/// `to` (already facing the sketch) moved onto sketch `ss` (#3198): centred on its geometry, and
/// zoomed out when that would not fit in the view; it never zooms in, so a zoom the user chose
/// stays. A sketch without geometry keeps its plane's origin. Centring on the origin alone left a
/// sketch drawn away from it (a part placed far from the origin, as imports often are) out of view.
pub(crate) fn onto_sketch(mut to: solidcraft_viewport::Camera, ss: &solidcraft_engine::doc::SolvedSketch) -> solidcraft_viewport::Camera {
    let Some((lo, hi)) = ss.sketch.bounds() else {
        to.target = ss.plane.origin;
        return to;
    };
    let mut b = Aabb3::default();
    for p in [lo, hi, cad_values::Vec2::new(lo.x, hi.y), cad_values::Vec2::new(hi.x, lo.y)] {
        b.add(ss.plane.to_world(p));
    }
    let keep = to.distance;
    to.fit(&solidcraft_engine::render::view_bounds(&b));
    if keep.is_finite() && keep > to.distance {
        to.distance = keep;
    }
    to
}

/// The side to look from at a plane with normal `n`: its own side, or with `again` the other
/// side when the view already looks from `n`, so a second Look At turns the view round (#1886).
pub(crate) fn facing(app: &SolveApp, n: Vec3, again: bool) -> Vec3 {
    if again && app.cam.back().dot(n) > 0.999 { -n } else { n }
}

pub(crate) fn sels(d: &Dialog, i: usize) -> &[Sel] {
    selection::items(&d.inputs, i)
}

/// The body every picked edge and face lies on, when they all lie on one. A face feature given
/// it finds its faces there alone; without it, it looks through every body for each point and
/// takes the one whose box is nearest, which in an assembly can be an enclosing part with no face
/// there ("no face at …") and meshes every part of a large design (#4555, as Shell names it).
fn single_body(picks: &[Sel]) -> Option<String> {
    let mut bodies = picks.iter().filter_map(|x| match x {
        Sel::Edge { body, .. } | Sel::Face { body, .. } => Some(body),
        _ => None,
    });
    bodies.next().filter(|first| bodies.all(|b| b == *first)).cloned()
}

/// `p` with the picked faces' or edges' body named ([`single_body`]).
fn with_single_body(mut p: Value, picks: &[Sel]) -> Value {
    if let Some(body) = single_body(picks) {
        p["body"] = json!(body);
    }
    p
}

/// Keep face intent in the command instead of the face's current edge expansion.
fn fillet_face_params(s: &Session, p: &mut Value, picks: &[Sel], owner: Option<&str>) -> Result<(), String> {
    if let Some(object) = p.as_object_mut() {
        object.remove("faces");
    }
    let selected = |body: &str| owner.is_none_or(|o| o == body);
    let state = crate::open_meshing::session_world(s);
    let faces: Result<Vec<Value>, String> = picks
        .iter()
        .filter_map(|x| match x {
            Sel::Face { body, index, .. } if selected(body) => Some(
                state
                    .body(body)
                    .and_then(|b| solidcraft_engine::doc::naming::face_names(b).get(*index).filter(|n| !n.is_empty()).cloned())
                    .map(Value::String)
                    .ok_or_else(|| "select faces first".to_string()),
            ),
            _ => None,
        })
        .collect();
    let faces = faces?;
    if !faces.is_empty() {
        p["faces"] = Value::Array(faces);
        p["edges"] = Value::Array(
            picks
                .iter()
                .filter_map(|x| match x {
                    Sel::Edge { body, point, .. } if selected(body) => Some(pt(*point)),
                    _ => None,
                })
                .collect(),
        );
        if p["edges"].as_array().is_some_and(Vec::is_empty)
            && let Some(object) = p.as_object_mut()
        {
            object.remove("edges");
        }
    }
    Ok(())
}

/// The points a fillet or chamfer takes, grouped by the body each lies on, in the order the
/// bodies were first picked. A picked face stands for its edges. A point is kept once per body (#12453).
/// An edited bounding solid's margin for each side, as `for_feature` keeps it in the dialog.
const KEPT_MARGINS: &str = "kept_margins";

/// An edited fillet's own radius per edge, as `for_feature` keeps it in the dialog.
const KEPT_EDGE_RADII: &str = "kept_edge_radii";

/// The `edge_radii` an edited fillet keeps with the picked `edges`: each edge its own, a newly
/// picked one the window's radius. `None` once the Radius field is changed (one radius for all),
/// with another type or smooth corners, or with Tangent Chain.
fn kept_edge_radii(d: &Dialog, radius: &str, lone_edges: bool, edges: &Value) -> Option<Value> {
    let kept = d.extra.get(KEPT_EDGE_RADII)?;
    let constant = d.extra.get("type").and_then(Value::as_str).is_none_or(|t| t == "constant");
    let chain = !lone_edges && d.extra.get("tangent_chain").and_then(Value::as_bool).unwrap_or(true);
    if !constant || chain || d.extra.contains_key("fit") || d.extra.contains_key("corner") || kept.get("radius")?.as_str() != Some(radius) {
        return None;
    }
    let point = |v: &Value| Some(Vec3::new(v.get(0)?.as_f64()?, v.get(1)?.as_f64()?, v.get(2)?.as_f64()?));
    let kept = kept.get("edges")?.as_array()?;
    let radii = edges.as_array()?.iter().map(|e| {
        let at = point(e);
        let own = kept.iter().find(|k| at.zip(k.get(0).and_then(point)).is_some_and(|(a, b)| a.dist(b) < 1e-9));
        own.and_then(|k| k.get(1)).cloned().unwrap_or_else(|| json!(radius))
    });
    Some(Value::Array(radii.collect()))
}

fn edges_by_body(s: &Session, picks: &[Sel]) -> Vec<(String, Vec<Vec3>)> {
    let st = crate::open_meshing::session_world(s);
    let mut groups: Vec<(String, Vec<Vec3>)> = Vec::new();
    let mut add = |body: &str, p: Vec3| {
        let i = match groups.iter().position(|(b, _)| b == body) {
            Some(i) => i,
            None => {
                groups.push((body.to_string(), Vec::new()));
                groups.len() - 1
            }
        };
        if !groups[i].1.iter().any(|q| q.dist(p) < 1e-9) {
            groups[i].1.push(p);
        }
    };
    for x in picks {
        match x {
            Sel::Edge { body, point, .. } => add(body.as_str(), *point),
            Sel::Face { body, index, .. } => {
                if let Some(b) = st.body(body) {
                    let m = b.mesh();
                    for e in face_round_edges(b, *index) {
                        if let Some(p) = m.edges.get(e) {
                            add(body.as_str(), polyline_mid(p));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    groups
}

/// Run the dialog's commands on the window thread, taking the Join its operation check already
/// evaluated for them (#6901).
fn run_primed(app: &mut SolveApp, d: &Dialog) -> Result<(), String> {
    let joined = apply_commands(app, d).ok().and_then(|cmds| app.op_check.joined_for(&cmds, app.session.revision));
    if let Some(joined) = &joined {
        app.session.prime(joined);
    }
    let r = run_dialog(app, d);
    app.session.unprime();
    r
}

pub(crate) fn run_dialog(app: &mut SolveApp, d: &Dialog) -> Result<(), String> {
    if let Kind::Sheet(crate::dialogs_sheet::Sm::ExportDxf { body, options }) = &d.kind {
        crate::dialogs_sheet::export_flat(app, body, Some(*options));
        return Ok(());
    }
    if let Kind::UrdfExport(f) = &d.kind {
        return crate::dialogs_urdf::run(app, f);
    }
    if let Kind::SdfExport(f) = &d.kind {
        return crate::dialogs_sdf::run(app, f);
    }
    if let Kind::StepExport { named_selections } = d.kind {
        // A keyboard confirmation can arrive while a save is holding the picker.
        if !crate::toolbar::FileAction::Export("step").enabled(app) {
            return Err(tr!(app, "a file operation is in progress").to_string());
        }
        crate::toolbar::export_step(app, named_selections);
        return Ok(());
    }
    if let Kind::Package(f) = &d.kind {
        return crate::dialogs_package::run(app, f);
    }
    if let Kind::InsertDesign(f) = &d.kind {
        return crate::dialogs_insert_design::run(app, f);
    }
    if let Kind::ModelGdt(k) = &d.kind {
        return crate::model_gdt::run(app, k, &d.inputs);
    }
    if let Kind::ViewDxf { dashed, tolerance, zero_origin } = &d.kind {
        return crate::dialogs_view_dxf::run(app, *dashed, *tolerance, *zero_origin);
    }
    if let Kind::ViewNavigator(form) = &d.kind {
        return crate::view_gizmo::run_dialog(app, form, &d.inputs);
    }
    // Saving asks for a file name first; `Err("")` is the user backing out of that.
    if let Kind::SaveMesh(k) = &d.kind {
        return crate::dialogs_save_mesh::run(app, k, &d.inputs);
    }
    if computes_on_ok(d) {
        let prepared = DialogComputation::new(app, d)?.compute()?;
        return adopt_dialog(app, prepared, d);
    }
    if let Kind::Assembly(k) = &d.kind
        && let Some(made) = crate::dialogs_assembly::run_new_component(app, k, &d.inputs)
    {
        return made;
    }
    let commands = apply_commands(app, d)?;
    if let Some((_, marker)) = d.editing {
        // Record the actual pre-edit timeline state in the command's undo snapshot.
        roll_marker(app, marker)?;
    }
    let mut replies = Vec::new();
    for (cmd, params) in commands {
        match app.run(&cmd, params) {
            Ok(reply) => {
                replies.push((cmd.clone(), reply.clone()));
                // A drive that stopped short says where, and why.
                if cmd == "joint.drive"
                    && let Some(why) = crate::dialogs_assembly::drive_stop(&reply)
                {
                    app.set_status(why, false);
                }
                if matches!(cmd.as_str(), "sketch.intersect" | "sketch.project")
                    && let Some(what) = link_status(app, &cmd, &reply)
                {
                    app.set_status(what, false);
                }
            }
            Err(error) => {
                if let Some((id, _)) = d.editing {
                    let position = app.session.doc.feature_index(id);
                    let _ = roll_marker(app, position);
                }
                return Err(error);
            }
        }
    }
    let made = crate::hole_place::holes_made(&replies);
    crate::hole_place::group_made(app, d, made);
    if let Kind::Section { offset, flip, hatch, edit, rx, ry, .. } = &d.kind {
        // The plane made: the one edited, else the one the command says it made (an added plane
        // takes the lowest free id, so it need not be the last).
        let replied =
            replies.iter().rev().find(|(cmd, _)| cmd == "inspect.section").and_then(|(_, r)| r.pointer("/section/id")).and_then(Value::as_u64);
        let made = match edit.or(replied) {
            Some(id) => app.session.section.iter().find(|c| c.id == id),
            None => app.session.section.last(),
        }
        .copied();
        // Programmatic geometry is reconstructed from the actual session, never cached.
        if let Some(c) = made.filter(|_| !(d.extra.contains_key("plane") && sels(d, 0).is_empty())) {
            let drafts = &mut app.tree.section_dialog;
            drafts.retain(|last| !(last.id == c.id && same_cut((c.origin, c.normal), last.cut)));
            drafts.push(SectionDraft {
                id: c.id,
                offset: offset.clone(),
                flip: *flip,
                hatch: *hatch,
                rx: rx.clone(),
                ry: ry.clone(),
                plane: sels(d, 0).to_vec(),
                cut: (c.origin, c.normal),
            });
            if drafts.len() > SECTION_DRAFTS {
                drafts.remove(0);
            }
        }
    }
    Ok(())
}

/// What an Intersect or Project added to the sketch, for the status line, and that it is hidden
/// when the sketch's Projected Geometries option is off: such a result showed nothing and said
/// nothing, so it looked as if the click had done nothing.
fn link_status(app: &SolveApp, cmd: &str, reply: &Value) -> Option<String> {
    let links = reply.get("links").and_then(Value::as_array)?;
    let ids = |key: &str| -> Vec<&str> {
        links.iter().flat_map(|l| l.get(key).and_then(Value::as_array).into_iter().flatten()).filter_map(Value::as_str).collect()
    };
    let (curves, points) = (ids("curves"), ids("points"));
    let world = app.session.world_state().ok();
    let sketch = app.session.active_sketch.and_then(|id| world.as_ref()?.sketch(id)).map(|s| &s.sketch);
    // A curve's ends and centre are points of its link too: a point counts on its own only when
    // no curve uses it (a projected vertex beside a projected edge).
    let lone = match sketch {
        Some(sk) => {
            // Once over the sketch, not once per point: a large outline returns many points.
            let on_curves: std::collections::HashSet<usize> = sk.curves.iter().flat_map(|c| c.kind.point_ids()).collect();
            let index: std::collections::HashMap<&str, usize> = sk.points.iter().enumerate().map(|(i, p)| (p.id.as_str(), i)).collect();
            points.iter().filter(|id| index.get(**id).is_some_and(|i| !on_curves.contains(i))).count()
        }
        None if curves.is_empty() => points.len(),
        None => 0,
    };
    let command = solidcraft_ui_text::tr_by_id(if cmd == "sketch.intersect" { "ui.intersect" } else { "ui.project" });
    let counted = |id: &str, n: usize| solidcraft_ui_text::format(id, &[("command", command), ("count", &n.to_string())]);
    let mut text = match (curves.len(), lone) {
        (0, 0) => return None,
        (1, 0) => counted("ui.sketch_links_added_curve", 1),
        (n, 0) => counted("ui.sketch_links_added_curves", n),
        (0, 1) => counted("ui.sketch_links_added_point", 1),
        (0, n) => counted("ui.sketch_links_added_points", n),
        (c, p) => tr!(
            "ui.sketch_links_added_curves_and_points",
            command = command,
            curves = &counted(if c == 1 { "ui.sketch_links_curve_count_one" } else { "ui.sketch_links_curve_count" }, c),
            points = &counted(if p == 1 { "ui.sketch_links_point_count_one" } else { "ui.sketch_links_point_count" }, p)
        ),
    };
    let linked = links.iter().any(|l| l.get("link").is_some_and(|l| !l.is_null()));
    if linked && sketch.is_some_and(|sk| sk.view.hide_projected) {
        text.push(' ');
        text.push_str(&tr!("ui.sketch_links_hidden", option = tr!("ui.show_projected_geometries")));
    }
    Some(text)
}

/// Section drafts kept: enough for Undo and Redo to find the dialog each plane was left at.
const SECTION_DRAFTS: usize = 64;

/// Edit Section Analysis: its dialog, where the dialog that made the section left it, so the cut
/// moves on from there.
pub fn edit_section(app: &mut SolveApp) {
    edit_section_plane(app, None);
}

/// Edit one plane of the section (`plane`, else its last): the dialog where the dialog that made
/// that plane left it. A plane made some other way opens with the viewport's Section status from
/// its actual geometry. Save moves it in place, keeping the others, and keeps it as a saved
/// section (the one it is, else a new one); a hidden one is shown.
pub fn edit_section_plane(app: &mut SolveApp, plane: Option<u64>) {
    app.start_section_edit();
    let Some(mut d) = app.dialog.take() else { return };
    if matches!(d.kind, Kind::Section { .. }) {
        load_section_plane(app, &mut d, plane);
    }
    app.dialog = Some(d);
}

/// Load one plane of the section (`plane`, else its last) into an open Section Analysis dialog,
/// as Edit opens it.
pub(crate) fn load_section_plane(app: &SolveApp, d: &mut Dialog, plane: Option<u64>) {
    let mut planes: Vec<solidcraft_engine::SectionPlane> = app.session.section.iter().chain(&app.session.section_hidden).copied().collect();
    planes.sort_by_key(|c| c.id);
    let Some(plane) = (match plane {
        Some(id) => planes.iter().find(|c| c.id == id),
        None => planes.last(),
    })
    .copied() else {
        return;
    };
    let edit = Some(plane.id);
    if let Some(name) = saved_section_of(app, &plane) {
        d.extra.insert("saved".into(), json!(name));
    }
    let last = section_draft(app, plane).cloned();
    let section_hatch = app.session.section_hatch;
    let geometry = app.preferences.viewport_section_status;
    match last {
        Some(last) => {
            let hatch = if edit.is_some() { section_hatch } else { last.hatch };
            d.kind = Kind::Section {
                offset: last.offset,
                flip: last.flip,
                hatch,
                add: false,
                edit,
                rx: last.rx,
                ry: last.ry,
                slice: false,
                thickness: length_default(&app.session, "0"),
            };
            if let Some(input) = d.inputs.first_mut() {
                input.items = last.plane;
            }
        }
        None if geometry => section_from_geometry(d, plane, section_hatch, edit),
        None if edit.is_some() => {
            d.kind = Kind::Section {
                offset: length_default(&app.session, "0"),
                flip: false,
                hatch: section_hatch,
                add: false,
                edit,
                rx: "0 deg".into(),
                ry: "0 deg".into(),
                slice: false,
                thickness: length_default(&app.session, "0"),
            }
        }
        None => {}
    }
    // A slice opens as one, with its thickness.
    if let Some(&t) = app.session.section_slices.get(&plane.id) {
        set_section_slice(d, t);
    }
}

/// Show a Section Analysis dialog's plane as a slice `t` thick (mm).
fn set_section_slice(d: &mut Dialog, t: f64) {
    if let Kind::Section { slice, thickness, flip, .. } = &mut d.kind {
        let s = format!("{t:.4}");
        let s = s.trim_end_matches('0').trim_end_matches('.');
        (*slice, *flip, *thickness) = (true, false, format!("{} mm", if s.is_empty() { "0" } else { s }));
    }
}

/// What the dialog that made this plane left (none: the plane was made some other way, or moved).
pub(crate) fn section_draft(app: &SolveApp, plane: solidcraft_engine::SectionPlane) -> Option<&SectionDraft> {
    app.tree.section_dialog.iter().rev().find(|last| last.id == plane.id && same_cut((plane.origin, plane.normal), last.cut))
}

/// The plane the Section Analysis dialog cuts on, turned by its X and Y Angle, and whether it is
/// turned. Unturned it is the plane picked, with its own axes: an origin or construction plane's
/// sketch x and y, a face's or a reloaded plane's as `Plane::from_normal` picks them. X Angle
/// turns it about that x, then Y Angle about its y as X Angle left it (right-handed); the
/// offset then runs along the turned normal.
pub(crate) fn section_cut(s: &Session, d: &Dialog) -> Result<(solidcraft_kernel::api::Plane, bool), String> {
    let base = section_base(s, d)?;
    let [a, b] = section_angles(s, d)?;
    let m = crate::gizmo::mul(&crate::gizmo::rotation(base.x, a), &crate::gizmo::rotation(base.y, b));
    let x = crate::gizmo::apply(&m, base.x);
    let y = crate::gizmo::apply(&m, base.y);
    Ok((solidcraft_kernel::api::Plane { x, y, ..base }, a != 0.0 || b != 0.0))
}

/// The dialog's X and Y Angle, in radians.
fn section_angles(s: &Session, d: &Dialog) -> Result<[f64; 2], String> {
    let Kind::Section { rx, ry, .. } = &d.kind else { return Err("not a section".into()) };
    let ang = |v: &str| match crate::length_input::eval(&s.doc, v, ValueKind::Angle) {
        Ok(a) if a.is_finite() => Ok(a),
        Ok(_) => Err("the angle is not a number".to_string()),
        Err(e) => Err(e.to_string()),
    };
    Ok([ang(rx)?, ang(ry)?])
}

/// The plane picked (or reloaded) for the section, before its angles.
fn section_base(s: &Session, d: &Dialog) -> Result<solidcraft_kernel::api::Plane, String> {
    let on = |o: Vec3, n: Vec3| solidcraft_kernel::api::Plane::from_normal(o, n).ok_or_else(|| "the plane needs a normal".to_string());
    match sels(d, 0).first() {
        None => {
            let p = d.extra.get("plane").ok_or("select a plane first")?;
            let v = |k: &str| p.get(k).and_then(|v| serde_json::from_value::<[f64; 3]>(v.clone()).ok()).map(|[x, y, z]| Vec3::new(x, y, z));
            on(v("origin").unwrap_or(Vec3::ZERO), v("normal").ok_or("select a plane first")?)
        }
        // The construction plane picked, by its feature id: another can share its name (#28984).
        Some(Sel::Plane { feature: Some(id), .. }) => solidcraft_engine::view::construction_planes(s)
            .into_iter()
            .find(|(f, ..)| f == id)
            .map(|(_, _, pl)| pl)
            .ok_or_else(|| "unknown plane".into()),
        Some(Sel::Plane { name, .. }) if matches!(name.as_str(), "XY" | "XZ" | "YZ") => {
            solidcraft_kernel::api::Plane::named(name).ok_or_else(|| "unknown plane".into())
        }
        Some(Sel::Face { body, index, point }) => {
            let (_, n) = planar_face(s, body, *index).ok_or("the face must be planar")?;
            on(*point, n)
        }
        // A construction plane keeps the reach it always had here: a feature answers to its own
        // name before the world planes do (an older design can hold a plane named `Top`), then a
        // datum key, then the origin aliases (#7313 review).
        Some(Sel::Plane { name, .. }) => solidcraft_engine::view::construction_planes(s)
            .into_iter()
            .find(|(_, n, _)| n == name)
            .map(|(_, _, pl)| pl)
            .or_else(|| plane_by_name(s, name))
            // A component's origin plane that was picked cuts even while its Origin folder is
            // hidden, as it is by default: the Browser lets it be picked there (#30152).
            .or_else(|| if s.doc.find_feature(name).is_none() { s.origin_plane(name) } else { None })
            .ok_or_else(|| "unknown plane".into()),
        _ => Err("pick a plane or a planar face".into()),
    }
}

/// Orbit rings on the section's plane: about its x (X Angle) and about its y as X Angle turned
/// it (Y Angle), where the plane cuts nearest the view's centre (its ghost's centre).
pub(crate) fn section_triad(app: &SolveApp, d: &Dialog) -> Option<crate::gizmo::Triad> {
    let base = section_base(&app.session, d).ok()?;
    // While a ring is dragged the rings keep the turn they had when the drag began: a ring drawn
    // on a frame that turns with its own angle follows the pointer only half way.
    let a = match d.extra.get("turn0").and_then(|v| serde_json::from_value::<[f64; 2]>(v.clone()).ok()) {
        Some([a0, _]) => a0,
        None => section_angles(&app.session, d).ok()?[0],
    };
    // The plane's frame turned by X Angle about its x.
    let turn = crate::gizmo::rotation(base.x, a);
    let (x, y, n) = (base.x, crate::gizmo::apply(&turn, base.y), crate::gizmo::apply(&turn, base.normal()));
    Some(crate::gizmo::Triad {
        center: section_shown(app, d).map_or(base.origin, |(centre, _)| centre),
        translate: false,
        rotate: true,
        frame: [x, y, n],
        axes: [false; 3],
        rings: [true, true, false],
    })
}

/// Where the open Section Analysis dialog's plane cuts now, as its ghost shows it: the point of
/// that plane nearest the point it turns about (the view's centre until the rings' centre is
/// dragged or a ring turned), and its normal (none until a plane is picked).
pub(crate) fn section_shown(app: &SolveApp, d: &Dialog) -> Option<(Vec3, Vec3)> {
    let Kind::Section { edit, .. } = &d.kind else { return None };
    let preview = crate::viewport::section_preview(app, d);
    let before = |id: u64| app.session.section.iter().chain(&app.session.section_hidden).any(|c| c.id == id);
    let c = match edit {
        Some(id) => preview.iter().find(|c| c.id == *id),
        None => preview.iter().find(|c| !before(c.id)),
    }?;
    let p = section_pivot(d).unwrap_or(app.cam.target);
    Some((p - c.normal * solidcraft_kernel::affine::distance_along(c.origin.into(), c.normal.into(), p.into()), c.normal))
}

/// The point the section's plane turns about, once set.
fn section_pivot(d: &Dialog) -> Option<Vec3> {
    let [x, y, z] = d.extra.get("pivot").and_then(|v| serde_json::from_value::<[f64; 3]>(v.clone()).ok())?;
    Some(Vec3::new(x, y, z))
}

/// A drag on the rings' centre moves the point the plane turns about over the plane, under the
/// pointer (`ray`, from the eye).
pub(crate) fn section_pivot_drag(app: &SolveApp, d: &mut Dialog, g: crate::gizmo::Drag, ray: (Vec3, Vec3)) {
    if g.handle != crate::gizmo::Handle::Ball {
        return;
    }
    let Some((c, n)) = section_shown(app, d) else { return };
    let (eye, dir) = ray;
    // Where the pointer's ray meets the plane (the kernel's distances along its normal).
    let along = |from: Vec3, to: Vec3| solidcraft_kernel::affine::distance_along(from.into(), n.into(), to.into());
    let towards = along(Vec3::ZERO, dir);
    if towards.abs() < 1e-9 {
        return;
    }
    let hit = eye + dir * (along(eye, c) / towards);
    // Held where it was grabbed, not jumping to the pointer.
    if g.started || !d.extra.contains_key("pivot_grab") {
        d.extra.insert("pivot_grab".into(), json!([c.x - hit.x, c.y - hit.y, c.z - hit.z]));
    }
    let [gx, gy, gz] = d.extra.get("pivot_grab").and_then(|v| serde_json::from_value::<[f64; 3]>(v.clone()).ok()).unwrap_or_default();
    d.extra.insert("pivot".into(), json!([hit.x + gx, hit.y + gy, hit.z + gz]));
    if g.done {
        d.extra.remove("pivot_grab");
    }
}

/// A drag on a section ring: its angle is what it was when the drag began plus the turn.
pub(crate) fn section_ring_drag(app: &SolveApp, d: &mut Dialog, g: crate::gizmo::Drag) {
    let crate::gizmo::Change::Rotate { axis, angle } = g.change else { return };
    if (g.started || !d.extra.contains_key("turn0"))
        && let Ok(a) = section_angles(&app.session, d)
    {
        d.extra.insert("turn0".into(), json!(a));
        // The plane turns about the rings' centre: that point stays on it.
        if let Some((c, _)) = section_shown(app, d) {
            d.extra.insert("pivot".into(), json!([c.x, c.y, c.z]));
        }
    }
    let a0: [f64; 2] = d.extra.get("turn0").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
    if let Kind::Section { rx, ry, .. } = &mut d.kind
        && let (Some(field), Some(from)) = ([rx, ry].into_iter().nth(axis), a0.get(axis))
    {
        // Any angle, held at a multiple of 5° within a degree of it (free with the modifier).
        let to = if crate::tool_modifiers::manipulator_free() { from + angle } else { crate::gizmo::sticky_angle(from + angle) };
        let s = format!("{:.4}", to.to_degrees());
        let s = s.trim_end_matches('0').trim_end_matches('.');
        *field = format!("{} deg", if s == "-0" || s.is_empty() { "0" } else { s });
    }
    // The distance that keeps the rings' centre on the turned plane (a positive one moves the cut
    // against the normal), written only when it changes.
    if let Some(p) = section_pivot(d)
        && let Ok((cut, _)) = section_cut(&app.session, d)
    {
        let to = solidcraft_kernel::affine::distance_along(p.into(), cut.normal().into(), cut.origin.into());
        if let Kind::Section { offset, .. } = &mut d.kind
            && crate::length_input::eval(&app.session.doc, offset, ValueKind::Length).map_or(true, |v| (v - to).abs() > 1e-6)
        {
            let s = format!("{to:.4}");
            let s = s.trim_end_matches('0').trim_end_matches('.');
            *offset = format!("{} mm", if s == "-0" || s.is_empty() { "0" } else { s });
        }
    }
    if g.done {
        d.extra.remove("turn0");
    }
}

/// The Section Analysis dialog on a plane's actual geometry: its distance from the parallel
/// plane through the origin, as the Section status shows it, and no plane picked.
/// Keep the draft in sync when the section list shows a saved cut.
pub(crate) fn load_shown_section(app: &SolveApp, d: &mut Dialog) {
    let planes = app.session.section.iter().chain(&app.session.section_hidden);
    let Some(plane) = planes.max_by_key(|plane| plane.id) else { return };
    let edit = (app.session.section.len() + app.session.section_hidden.len() > 1).then_some(plane.id);
    section_from_geometry(d, *plane, app.session.section_hatch, edit);
}

fn section_from_geometry(d: &mut Dialog, plane: solidcraft_engine::SectionPlane, hatch: bool, edit: Option<u64>) {
    let o = [plane.origin.x, plane.origin.y, plane.origin.z];
    let n = [plane.normal.x, plane.normal.y, plane.normal.z];
    let Some((_, distance, canonical)) = crate::viewport_status::section_coordinates(o, n) else { return };
    let flip = n.iter().zip(canonical).map(|(a, b)| a * b).sum::<f64>() < 0.0;
    // A positive distance moves the cut against the normal.
    d.kind = Kind::Section {
        offset: format!("{} mm", 0.0 - distance),
        flip,
        hatch,
        add: false,
        edit,
        rx: "0 deg".into(),
        ry: "0 deg".into(),
        slice: false,
        thickness: "0 mm".into(),
    };
    if let Some(input) = d.inputs.first_mut() {
        input.items.clear();
    }
    let base = o.into_iter().zip(canonical).map(|(o, n)| o - n * distance).collect::<Vec<_>>();
    d.extra.insert("plane".into(), json!({"origin": base, "normal": canonical}));
}

/// The first "Section N" no saved section of the design is called.
pub(crate) fn next_section_name(s: &Session) -> String {
    (1..)
        .map(|n| tr!("section.plane_row", n = &n.to_string()).to_string())
        .find(|name| !s.doc.saved_sections.iter().any(|x| &x.name == name))
        .unwrap_or_default()
}

/// Whether a plane of the section is a saved one: the same cut, and the same slice if any.
fn same_plane(app: &SolveApp, c: &solidcraft_engine::SectionPlane, p: &solidcraft_engine::doc::SavedSectionPlane) -> bool {
    same_cut((c.origin, c.normal), (p.origin, p.normal)) && app.session.section_slices.get(&c.id).copied() == p.slice
}

/// The saved section a plane of the section is (one of its planes is that cut), if any.
pub(crate) fn saved_section_of(app: &SolveApp, c: &solidcraft_engine::SectionPlane) -> Option<String> {
    app.session.doc.saved_sections.iter().find(|x| x.planes.iter().any(|p| !p.hidden && same_plane(app, c, p))).map(|x| x.name.clone())
}

/// The planes of the section a saved section is, on show or hidden.
pub(crate) fn saved_section_planes(app: &SolveApp, name: &str) -> Vec<solidcraft_engine::SectionPlane> {
    let Some(saved) = app.session.doc.saved_sections.iter().find(|x| x.name == name) else { return Vec::new() };
    app.session
        .section
        .iter()
        .chain(&app.session.section_hidden)
        .filter(|c| saved.planes.iter().any(|p| !p.hidden && same_plane(app, c, p)))
        .copied()
        .collect()
}

/// Open the Section Analysis dialog on a saved section: on its plane where the section has it,
/// else on the plane it keeps (Save then shows it again).
pub fn edit_saved_section(app: &mut SolveApp, name: &str) {
    if let Some(c) = saved_section_planes(app, name).first().copied() {
        edit_section_plane(app, Some(c.id));
        // A saved section always opens on its plane, if not as a dialog left it, as it stands.
        let hatch = app.session.section_hatch;
        if let Some(d) = app.dialog.as_mut()
            && matches!(d.kind, Kind::Section { .. })
        {
            if !d.extra.contains_key("plane") && !d.inputs.first().is_some_and(|i| !i.items.is_empty()) {
                section_from_geometry(d, c, hatch, Some(c.id));
                if let Some(&t) = app.session.section_slices.get(&c.id) {
                    set_section_slice(d, t);
                }
            }
            // Save keeps the section opened, even where another one has the same cut.
            d.extra.insert("saved".into(), json!(name));
        }
        return;
    }
    let Some(saved) = app.session.doc.saved_sections.iter().find(|x| x.name == name).cloned() else { return };
    let Some(p) = saved.planes.iter().find(|p| !p.hidden).or(saved.planes.first()) else { return };
    app.start_section_edit();
    let Some(mut d) = app.dialog.take() else { return };
    if matches!(d.kind, Kind::Section { .. }) {
        section_from_geometry(&mut d, solidcraft_engine::SectionPlane { id: 0, origin: p.origin, normal: p.normal }, saved.hatch, None);
        if let Some(t) = p.slice {
            set_section_slice(&mut d, t);
        }
        d.extra.insert("saved".into(), json!(name));
    }
    app.dialog = Some(d);
}

/// What the Section Analysis dialog's OK made for one plane (its id): its distance, flip and
/// plane pick, and the cut (origin, normal) they made, so Edit reopens the dialog where it was
/// while that plane stands there.
#[derive(Clone, Debug)]
pub struct SectionDraft {
    pub id: u64,
    pub offset: String,
    pub flip: bool,
    pub hatch: bool,
    pub rx: String,
    pub ry: String,
    pub plane: Vec<Sel>,
    pub cut: (Vec3, Vec3),
}

/// The same cut, up to rounding.
fn same_cut(a: (Vec3, Vec3), b: (Vec3, Vec3)) -> bool {
    cad_geom::plane_geom::same_cut(a, b)
}

/// Placement used to edit a definition in the selected authoring occurrence.
pub(crate) fn feature_frame(s: &Session, component: u64) -> solidcraft_engine::doc::Mat {
    if component == s.active_component { s.active_component_frame() } else { s.placed_document().component_transform(component) }
}

/// The dialog and command receive world geometry, while a saved rectangular or circular pattern
/// is in its component's frame.
fn pattern_to_world(s: &Session, f: &mut solidcraft_engine::doc::Feature) {
    if f.component != 0 && matches!(f.kind, FeatureKind::Pattern { pattern: PatternKind::Rectangular { .. } | PatternKind::Circular { .. }, .. }) {
        f.kind.transform_geometry(&feature_frame(s, f.component));
    }
}

/// The feature dialog's current operation name for a reviewed issue draft.
pub(crate) fn report_title(d: &Dialog) -> String {
    title_of(d).to_string()
}

fn ink_scale_factor(app: &SolveApp, factor: &str) -> Result<f64, &'static str> {
    app.session
        .doc
        .eval(factor, ValueKind::Unitless)
        .ok()
        .filter(|factor| (0.01..=100.0).contains(factor))
        .ok_or_else(|| tr!("sketch.brush_3d.scale_range"))
}

/// The commands OK runs (an edit rebuilds its feature in place); the live preview runs the same.
pub fn apply_commands(app: &SolveApp, d: &Dialog) -> Result<Vec<(String, Value)>, String> {
    commands_for_apply(app, d, false)
}

fn commands_for_apply(app: &SolveApp, d: &Dialog, preview: bool) -> Result<Vec<(String, Value)>, String> {
    // Remove Tube on every tube of an edited Frame Member: OK deletes it, as `frame.remove_member`
    // does with its last tube. (All Lines with nothing loaded is a sketch that lost its lines,
    // not tubes taken out.)
    if let (Kind::Frame(m), Some((id, _))) = (&d.kind, d.editing)
        && !m.all
        && sels(d, 0).is_empty()
    {
        return Ok(vec![("timeline.delete".into(), json!({ "feature": id }))]);
    }
    let mut normalized = d.clone();
    // The Name row (#18668): left blank it is the default name when making a feature and the name
    // it has when editing one; an edit that gives another name renames it after the rebuild.
    let rename = feature_dialog_rename(app, &mut normalized)?;
    normalized.sync_material(&app.session);
    for value in crate::length_input::fields(&app.session.doc, &mut normalized.kind) {
        *value = crate::length_input::expression(&app.session.doc, value, ValueKind::Length);
    }
    crate::length_input::extra(&mut normalized.extra, |e| crate::length_input::expression(&app.session.doc, e, ValueKind::Length));
    let mut cmds = dialog_commands_for(app, &normalized, preview)?;
    apply_keep_removed(d, &mut cmds);
    apply_body_name(d, &mut cmds);
    crate::dialogs_new_component::apply(app, d, &mut cmds)?;
    for (command, params) in &mut cmds {
        crate::sketch_tools::projection_policy(app, command, params);
    }
    exact_regions(d, &mut cmds);
    crate::op_auto::scope_targets(app, d, &mut cmds)?;
    if crate::hole_folder::active(d) {
        return crate::hole_folder::commands(app, d, cmds);
    }
    if let Some((id, _)) = d.editing {
        // An edit rebuilds one feature: a selection that makes several commands (places on a face
        // added to a hole at sketch points) is refused, not applied by its first command alone.
        if cmds.len() > 1 && matches!(d.kind, Kind::Sheet(crate::dialogs_sheet::Sm::Hardware { .. })) {
            return Err("an edit changes one feature: pick the points of one sketch, or one place on a face".into());
        }
        let (cmd, mut params) = cmds.into_iter().next().ok_or("nothing to apply")?;
        if let Some(feature) = app.session.doc.feature(id) {
            // A feature left with what an extrude takes without `profiles` (every profile, or the
            // drawn material, #33362) keeps that while its picks are unchanged, so it goes on
            // following the sketch instead of being saved as the profiles it has now.
            let original_default = match &feature.kind {
                FeatureKind::Extrude { sketch, profiles: sel @ (ProfileSel::All | ProfileSel::DrawnMaterial), thin, .. }
                    if thin.as_ref().is_none_or(|t| t.outline) =>
                {
                    Some((*sketch, sel.clone()))
                }
                FeatureKind::Revolve { sketch, profiles: sel @ (ProfileSel::All | ProfileSel::DrawnMaterial), .. }
                | FeatureKind::Emboss { sketch, profiles: sel @ (ProfileSel::All | ProfileSel::DrawnMaterial), .. }
                | FeatureKind::CellGrid { sketch, profiles: sel @ (ProfileSel::All | ProfileSel::DrawnMaterial), .. }
                | FeatureKind::Sweep { sketch, profiles: sel @ (ProfileSel::All | ProfileSel::DrawnMaterial), .. }
                | FeatureKind::SheetBase { sketch, profiles: sel @ (ProfileSel::All | ProfileSel::DrawnMaterial), .. }
                | FeatureKind::Coil { sketch: Some(sketch), profiles: sel @ (ProfileSel::All | ProfileSel::DrawnMaterial), .. }
                | FeatureKind::SheetTab { sketch, profiles: sel @ (ProfileSel::All | ProfileSel::DrawnMaterial), .. } => Some((*sketch, sel.clone())),
                FeatureKind::LivingHinge { sketch, profiles: ProfileSel::DrawnMaterial, .. } => Some((*sketch, ProfileSel::DrawnMaterial)),
                _ => None,
            };
            // A thin extrude along curves takes no profiles: an extrude of every profile turned
            // thin along curves in its editor keeps only the curves the dialog sends. One along
            // the areas' outline takes them, and keeps "all" as a solid one does (#29484).
            let along_curves = params.get("thin").and_then(Value::as_bool).unwrap_or(false) && params.get("profiles").is_none();
            if let Some((sketch, original)) = original_default
                && !along_curves
                && !d.profile_selection_changed
                && let Some(ss) = crate::open_meshing::session_world(&app.session).sketch(sketch.0)
            {
                let mut ss = ss.clone();
                if let FeatureKind::Revolve { axis, .. } = &feature.kind {
                    solidcraft_engine::doc::revolve_axis_profiles(&mut ss, sketch, axis);
                }
                let mut selected: Vec<usize> = sels(d, 0)
                    .iter()
                    .filter_map(|item| match item {
                        Sel::Profile { sketch: id, index } if *id == sketch => Some(*index),
                        _ => None,
                    })
                    .collect();
                selected.sort_unstable();
                selected.dedup();
                if original == ProfileSel::All && selected == (0..ss.profiles.len()).collect::<Vec<_>>() && sels(d, 0).len() == selected.len() {
                    params["profiles"] = json!("all");
                }
                // A thin wall along the outline names its sides by the outline's curves as they are
                // now, so it takes the profiles picked: the engine refuses the default there.
                let thin = params.get("thin").and_then(Value::as_bool).unwrap_or(false);
                if original == ProfileSel::DrawnMaterial
                    && !thin
                    && !d.profiles_picked_in.contains(&sketch.0)
                    && sels(d, 0).len() == selected.len()
                    && selected == default_material_in(d, sketch.0, &ss)
                {
                    params["profiles"] = json!({"type": "drawn_material"});
                }
            }
            // A Loft section that was every profile of its sketch stays "all" while the picks are
            // unchanged: "all" keeps text counters as holes, which its indices would fill.
            if let FeatureKind::Loft { sections, .. } = &feature.kind
                && !d.profile_selection_changed
                && let Some(edited) = params.get_mut("sections").and_then(Value::as_array_mut)
                && edited.len() == sections.len()
            {
                let world = crate::open_meshing::session_world(&app.session);
                for (sec, out) in sections.iter().zip(edited.iter_mut()) {
                    let Some(ss) = world.sketch(sec.sketch.0).filter(|_| sec.profiles == ProfileSel::All && sec.point.is_none()) else { continue };
                    let all: Vec<Value> = (0..ss.profiles.len()).map(|i| json!(i)).collect();
                    if out.get("sketch").and_then(Value::as_u64) == Some(sec.sketch.0) && out.get("profiles").and_then(Value::as_array) == Some(&all)
                    {
                        out["profiles"] = json!("all");
                    }
                }
            }
            // A section left with the default pick (`drawn_material`, #33362) keeps it while no
            // profile of its sketch was picked, also when other sections were added or taken
            // away: the n-th section of a sketch is matched with the n-th one sent.
            if let FeatureKind::Loft { sections, .. } = &feature.kind
                && !d.profile_selection_changed
                && let Some(edited) = params.get_mut("sections").and_then(Value::as_array_mut)
            {
                let world = crate::open_meshing::session_world(&app.session);
                for (k, sec) in sections.iter().enumerate() {
                    if sec.profiles != ProfileSel::DrawnMaterial || sec.point.is_some() || d.profiles_picked_in.contains(&sec.sketch.0) {
                        continue;
                    }
                    let Some(ss) = world.sketch(sec.sketch.0) else { continue };
                    let nth = sections[..k].iter().filter(|other| other.sketch == sec.sketch).count();
                    let Some(out) = edited.iter_mut().filter(|out| out.get("sketch").and_then(Value::as_u64) == Some(sec.sketch.0)).nth(nth) else {
                        continue;
                    };
                    let taken: Vec<u64> = default_material_in(d, sec.sketch.0, ss).into_iter().map(|i| i as u64).collect();
                    let Some(list) = out.get("profiles").and_then(Value::as_array) else { continue };
                    let mut sent: Vec<u64> = list.iter().filter_map(Value::as_u64).collect();
                    sent.sort_unstable();
                    if sent.len() == list.len() && sent == taken {
                        out["profiles"] = json!({"type": "drawn_material"});
                    }
                }
            }
        }
        let mut cmds = vec![("timeline.redefine".into(), json!({"feature": id, "command": cmd, "params": params}))];
        if let Some(name) = rename {
            cmds.push(("timeline.rename".into(), json!({"feature": id, "name": name})));
        }
        return Ok(cmds);
    }
    Ok(cmds)
}

/// A feature dialog's Name row: blank keeps the name when editing. Extrude also suggests a
/// name when creating a feature; an untouched suggestion is left to the engine. Edited names
/// are applied with timeline.rename, since timeline.redefine does not rename a feature.
/// Refuse a duplicate before the edit runs. Other dialogs keep the editor-only text separate
/// from any command-specific parameter called "name".
fn feature_dialog_rename(app: &SolveApp, d: &mut Dialog) -> Result<Option<String>, String> {
    let extrude = matches!(d.kind, Kind::Extrude { .. });
    let key = if extrude { "name" } else { "feature_edit_name" };
    if !extrude && d.editing.is_none() && !dense::names_when_new(d) {
        return Ok(None);
    }
    let name = d.extra.remove(key).and_then(|v| v.as_str().map(|n| n.trim().to_string())).unwrap_or_default();
    let suggested = if extrude { d.extra.remove("name_default").and_then(|v| v.as_str().map(str::to_string)) } else { None };
    if name.is_empty() {
        return Ok(None);
    }
    match d.editing {
        None => {
            if suggested.as_deref() != Some(name.as_str()) {
                // A name belongs to the component that holds the feature (#11258): a new feature
                // goes into the active component.
                let component = app.session.active_component;
                if !extrude
                    && app.session.doc.features.iter().any(|f| f.component == component && solidcraft_engine::doc::same_feature_name(&f.name, &name))
                {
                    return Err(format!("another feature is called `{name}`"));
                }
                d.extra.insert("name".into(), json!(name));
            }
            Ok(None)
        }
        Some((id, _)) => {
            let Some(feature) = app.session.doc.feature(id) else { return Ok(None) };
            if feature.name == name {
                return Ok(None);
            }
            if app
                .session
                .doc
                .features
                .iter()
                .any(|f| f.id != id && f.component == feature.component && solidcraft_engine::doc::same_feature_name(&f.name, &name))
            {
                return Err(format!("another feature is called `{name}`"));
            }
            Ok(Some(name))
        }
    }
}

/// A dialog highlights exactly the profile regions it picks, so its commands build exactly those:
/// a region cut off by the projected outline of the face a sketch is on stays the one region
/// clicked (#6724). Without `exact_regions` a command grows such a pick to the whole drawn profile
/// (#5302), which the highlight and the count would not show.
fn exact_regions(d: &Dialog, cmds: &mut [(String, Value)]) {
    if !d.inputs.iter().any(|input| input.items.iter().any(|item| matches!(item, Sel::Profile { .. }))) {
        return;
    }
    for (_, params) in cmds {
        if let Some(map) = params.as_object_mut()
            && (map.contains_key("profiles") || map.contains_key("sections"))
        {
            map.insert("exact_regions".into(), json!(true));
        }
    }
}

/// The commands the live preview runs: OK's, with a joint's motion while it animates, and a
/// component Move/Copy moves by its placement drawn as its bodies moved.
pub fn preview_commands(app: &SolveApp, d: &Dialog) -> Result<Vec<(String, Value)>, String> {
    if matches!(&d.kind, Kind::ScanAlign(f) if f.target_cloud.is_some()) {
        // Point clouds preview their rigid alignment directly via `dialogs_scan_align::preview_cloud_transform`.
        return Ok(Vec::new());
    }
    let mut cmds = commands_for_apply(app, d, true)?;
    // An Insert SVG/DXF window previews the drawing once, as drawn (its middle at the sketch's
    // origin), and moves that preview for each position, size and angle: importing again for
    // every value read, added and evaluated the whole drawing each time (docs/perf.md).
    if let Kind::InsertDrawing(p) = &d.kind {
        crate::dialogs_insert_drawing::preview_placement(p, &mut cmds);
    }
    if let Kind::Assembly(k) = &d.kind {
        crate::dialogs_assembly::animate(app, k, &mut cmds);
    }
    if matches!(d.kind, Kind::Move { .. }) {
        crate::dialogs_move::preview(app, d, &mut cmds);
    }
    // A standard part's modelled thread takes seconds to cut: the preview shows where the part
    // goes and how big it is, with its thread left cosmetic; OK cuts it.
    if let Kind::PartSize(k) = &d.kind {
        crate::dialogs_part_size::preview(k, &mut cmds);
    }
    if let Kind::EndPlate(k) = &d.kind {
        crate::dialogs_end_plate::preview(app, k, &mut cmds);
    }
    if matches!(d.kind, Kind::Part(_)) {
        for (_, p) in &mut cmds {
            if p.get("thread").and_then(Value::as_str) == Some("modeled")
                && let Value::Object(m) = p
            {
                m.insert("thread".into(), json!("cosmetic"));
            }
        }
    }
    Ok(cmds)
}

/// The unwrapped pattern command, with every member enabled for viewport picking.
pub(crate) fn pattern_skip_params(app: &SolveApp, d: &Dialog) -> Option<(&'static str, Value)> {
    let pattern = d.pattern_skip_command()?;
    let (cmd, mut params) = apply_commands(app, d).ok()?.into_iter().next()?;
    if cmd == "timeline.redefine" && params.get("command")?.as_str() == Some(pattern) {
        params = params.get_mut("params")?.take();
    } else if cmd != pattern {
        return None;
    }
    clear_pattern_exclusions(&mut params);
    Some((pattern, params))
}

fn clear_pattern_exclusions(params: &mut Value) {
    if let Some(fields) = params.as_object_mut() {
        for key in ["skip", "skip_members"] {
            fields.remove(key);
        }
    }
}

/// Preview all the editable copies, keeping the original command for OK and for a fallback
/// when a skipped copy would make the full pattern fail.
pub(crate) fn pattern_edit_all_copies(commands: &[(String, Value)]) -> Option<[(String, Value); 1]> {
    let [(command, params)] = commands else { return None };
    if command != "timeline.redefine"
        || !matches!(
            params.get("command").and_then(Value::as_str),
            Some("solid.pattern.rectangular" | "solid.pattern.circular" | "solid.pattern.path")
        )
    {
        return None;
    }
    let fields = params.get("params")?.as_object()?;
    if !["skip", "skip_members"].iter().any(|key| fields.get(*key).and_then(Value::as_array).is_some_and(|items| !items.is_empty())) {
        return None;
    }
    let mut all = params.clone();
    clear_pattern_exclusions(all.get_mut("params")?);
    Some([(command.clone(), all)])
}

/// A wrapped Emboss edit keeps its profile guide in the saved author occurrence.
/// An invalid saved context must not draw the guide at a different occurrence.
pub(crate) fn emboss_profile_plane(app: &SolveApp, sketch: u64) -> Result<Option<cad_values::Plane>, String> {
    let Some(dialog) = app.dialog.as_ref() else { return Ok(None) };
    emboss_plane_of(app, dialog, sketch)
}

/// [`emboss_profile_plane`] for `dialog`, which a placement handle's drag has taken out of the app.
pub(crate) fn emboss_plane_of(app: &SolveApp, dialog: &Dialog, sketch: u64) -> Result<Option<cad_values::Plane>, String> {
    if !matches!(dialog.kind, Kind::Emboss { .. }) {
        return Ok(None);
    }
    let Some((feature, _)) = dialog.editing else { return Ok(None) };
    let Some(feature) = app.session.doc.feature(feature) else { return Err("the edited feature is missing".into()) };
    let FeatureKind::Emboss { sketch: source, face: Some(face), .. } = &feature.kind else { return Ok(None) };
    if *source != sketch {
        return Ok(None);
    }
    let model = app.session.model.state();
    let sketch = model.sketch(sketch).ok_or("the Emboss sketch is missing")?;
    let body = model.body(&face.body).ok_or("the Emboss target body is missing")?;
    let owner = app.session.doc.feature(sketch.feature).map(|feature| feature.component).unwrap_or(0);
    let plane = sketch.plane;
    let frame = face.sketch_frame(&app.session.doc, feature.component, owner, body).map_err(|error| error.to_string())?;
    cad_values::Plane::new(
        solidcraft_engine::doc::apply_point(&frame, plane.origin),
        solidcraft_engine::doc::apply_vector(&frame, plane.x),
        solidcraft_engine::doc::apply_vector(&frame, plane.y),
    )
    .map(Some)
    .ok_or_else(|| "the Emboss author frame is degenerate".into())
}

/// A Scale's base point pick as the reference `solid.scale` saves: a vertex (the origin), a face,
/// an edge, a sketch point or a construction point.
fn scale_pick(s: &Session, x: &Sel) -> Option<Value> {
    Some(match x {
        Sel::Vertex { body, .. } if body.is_empty() => json!({"type": "origin"}),
        Sel::Vertex { point, .. } => json!({"vertex": pt(*point)}),
        Sel::Face { point, .. } => json!({"face": pt(*point)}),
        Sel::Edge { point, .. } => json!({"edge": pt(*point)}),
        Sel::ExternalSketchPoint { sketch, id } => json!({"sketch": sketch, "point": id}),
        Sel::SketchPoint { id } => match id.split_once(':') {
            Some((sketch, point)) => json!({"sketch": sketch.parse::<u64>().ok()?, "point": point}),
            None => json!({"sketch": s.active_sketch?, "point": id}),
        },
        Sel::ConstructionPoint { name, feature } => json!({"construct_point": Sel::pick_key(name, *feature)}),
        _ => return None,
    })
}

/// A Pipe's or a Pattern on Path's path into its command's parameters (#16084): a chain of a
/// body's edges (`path_body`, `path_edges`), or the curves of one sketch (`path_sketch`, `path`).
fn put_path(app: &SolveApp, picks: &[Sel], p: &mut Value) -> Result<(), String> {
    if let Some((body, edges)) = crate::dialogs_sweep::edge_path(picks)? {
        p["path_body"] = json!(body);
        p["path_edges"] = json!(edges);
    } else {
        p["path_sketch"] = json!(picks_sketch(app, picks, None).ok_or("the path curves must be in one sketch")?);
        p["path"] = json!(picks.curve_ids());
    }
    Ok(())
}

/// A stored path as the Path input's picks: the edges on the body the path was picked on, or
/// the sketch's curves (#16084).
fn path_sels(
    s: &Session,
    path_sketch: &solidcraft_engine::doc::SketchId,
    path: &[String],
    path_body: &Option<solidcraft_engine::doc::BodyName>,
    path_edges: &[solidcraft_engine::doc::Position],
) -> Vec<Sel> {
    match path_body {
        Some(body) => path_edges.iter().filter_map(|p| edge_sel_on(s, Some(body.0.as_str()), p.0)).collect(),
        None => path.iter().map(|id| crate::selection::curve_pick(id, path_sketch.0, s.active_sketch)).collect(),
    }
}

/// Whether `command` makes a construction plane or axis, which Reverse normal or Reverse
/// direction turns the other way (#30164).
pub(crate) fn reversible(command: &str) -> bool {
    command.starts_with("construct.plane.") || command.starts_with("construct.axis.")
}

/// The commands (id, parameters) a dialog's OK runs. A window with Target Bodies sends what the
/// box holds with each command that takes an operation ([`targets::put`]).
fn dialog_commands(app: &SolveApp, d: &Dialog) -> Result<Vec<(String, Value)>, String> {
    dialog_commands_for(app, d, false)
}

fn dialog_commands_for(app: &SolveApp, d: &Dialog, preview: bool) -> Result<Vec<(String, Value)>, String> {
    let mut cmds = feature_commands(app, d, preview)?;
    if d.reverse {
        for (command, p) in &mut cmds {
            if let Some(p) = p.as_object_mut().filter(|_| reversible(command)) {
                p.insert("reverse".into(), json!(true));
            }
        }
    }
    if targets::input(d).is_some() {
        for (_, p) in &mut cmds {
            if p.get("operation").and_then(Value::as_str).is_some_and(|o| OPS.contains(&o)) {
                targets::put(d, p);
            }
        }
    }
    Ok(cmds)
}

/// [`dialog_commands`] as each window builds them.
fn feature_commands(app: &SolveApp, d: &Dialog, preview: bool) -> Result<Vec<(String, Value)>, String> {
    let s = &app.session;
    let need = |i: usize, what: &str| -> Result<(), String> { if sels(d, i).is_empty() { Err(format!("select {what} first")) } else { Ok(()) } };
    let profiles = || -> (Value, Value) {
        let ps: Vec<(u64, usize)> = sels(d, 0).profiles();
        let sketch = ps.first().map(|x| x.0);
        (sketch.map(|id| json!(id)).unwrap_or(Value::Null), json!(ps.iter().filter(|x| Some(x.0) == sketch).map(|x| x.1).collect::<Vec<_>>()))
    };
    let face_points = |i: usize| -> Vec<Value> { sels(d, i).face_points().into_iter().map(pt).collect() };
    // An empty Thickness is no value to shell with: OK waits for one instead of the command
    // refusing it with an error that asks for an issue report (#960).
    if let Kind::Shell { thickness } = &d.kind
        && thickness.trim().is_empty()
    {
        return Err("enter the thickness".into());
    }
    let (cmd, params): (&str, Value) = match &d.kind {
        Kind::ChatContext => return Err("the chat takes these picks; nothing runs".into()),
        Kind::PluginPick { .. } => return Err("the plugin's dialog takes these picks; nothing runs here".into()),
        Kind::Extrude {
            distance,
            direction,
            operation,
            distance2,
            taper,
            taper_present,
            taper2,
            to_offset,
            start,
            offset_start,
            symmetric_offset,
            all,
            all2,
            to_offset2,
            thin,
            wall,
            wall_side,
            wall2,
            ..
        } => {
            need(0, if *thin { "curves or profiles" } else { "profiles or a planar face" })?;
            let mut common = json!({"distance": distance, "direction": DIRS.get(*direction).copied().unwrap_or("positive"), "operation": OPS.get(*operation).copied().unwrap_or("new")});
            let tapered = s.doc.eval(taper, ValueKind::Angle).map(|v| v.abs() > 1e-12).unwrap_or(!taper.trim().is_empty());
            if two_sided(*direction) {
                // The distance only counts for a Distance second side: text left in the hidden field
                // of an All or To Object 2 side is not read (the command saves 0 for it).
                if !*all2 && !object_on(&d.inputs, TO_OBJECT2) {
                    common["distance2"] = json!(distance2);
                }
                if *all2 {
                    common["through_all2"] = json!(true);
                }
                if object_on(&d.inputs, TO_OBJECT2) {
                    common["to2"] = object_point(&d.inputs, TO_OBJECT2).ok_or("select the object the second side extrudes to")?;
                    put(&mut common, &[("to_offset2", to_offset2)]);
                }
            }
            // A taper drafts every side, the second its own when given; not where the build
            // refuses one (see `extrude_taper_shown`), so those keep building straight.
            if extrude_taper_shown(*direction, *thin, *offset_start && *symmetric_offset) {
                if *taper_present || tapered {
                    common["taper"] = json!(taper);
                }
                // Taper Angle 2 is for a Distance second side only (hidden for All and To Object,
                // which the build refuses a taper with), so text left in it is not sent there.
                if two_sided(*direction) && !*all2 && !object_on(&d.inputs, TO_OBJECT2) && !taper2.trim().is_empty() {
                    common["taper2"] = json!(taper2);
                }
            }
            put(&mut common, &[("start_offset", start)]);
            if *direction == 2 && *offset_start && *symmetric_offset {
                common["symmetric_offset"] = json!(true);
            }
            if *all {
                common["through_all"] = json!(true);
            }
            if to_object_on(&d.inputs) {
                common["to"] = object_point(&d.inputs, TO_OBJECT).ok_or("select the object to extrude to")?;
                put(&mut common, &[("to_offset", to_offset)]);
            }
            // The To bodies join only from Target Bodies, where the window shows them: an edited
            // older Join To Object, which joined them whatever its targets said, changes too.
            if OPS.get(*operation) == Some(&"join") && (common.get("to").is_some() || common.get("to2").is_some()) {
                common["to_body_apart"] = json!(true);
            }
            if object_on(&d.inputs, FROM_OBJECT) {
                common["from"] = object_point(&d.inputs, FROM_OBJECT).ok_or("select the object to extrude from")?;
            }
            // Join, Cut and Intersect use the bodies picked in Target Bodies. None picked: every body the
            // extrusion touches, with no default stored at OK (the box says so).
            // Target Bodies are sent as the box says ([`dialog_commands`]), not as edited.
            let extrude_targets = targets::input(d);
            let with = |extra: Value| -> Value {
                let mut p = common.clone();
                if let (Value::Object(m), Value::Object(e)) = (&mut p, extra) {
                    m.extend(e);
                    for (k, v) in &d.extra {
                        // The edited targets are in Target Bodies, emptied or not; the Component
                        // Name goes with New Component only (`dialogs_new_component::apply`).
                        if matches!(k.as_str(), "targets" | "target_features") && extrude_targets.is_some() || k == crate::dialogs_new_component::NAME
                        {
                            continue;
                        }
                        m.entry(k.clone()).or_insert_with(|| v.clone());
                    }
                }
                p
            };
            // Areas of one sketch alone: the wall follows their outline, the pieces of the curves
            // that bound them, and the extrude keeps the areas as its pick (#29484).
            let areas = sels(d, 0).profiles();
            let one_sketch_of_areas = !areas.is_empty()
                && areas.len() == sels(d, 0).len()
                && areas.iter().all(|(id, _)| areas.first().is_some_and(|(first, _)| first == id));
            if *thin && one_sketch_of_areas {
                let (sketch, indices) = profiles();
                let mut wall_params = json!({"sketch": sketch, "thin": true, "profiles": indices, "thickness": wall, "side": WALL_SIDES.get(*wall_side).copied().unwrap_or("center")});
                if *wall_side == 3 {
                    wall_params["thickness2"] = json!(wall2);
                }
                return Ok(vec![("solid.extrude".to_string(), with(wall_params))]);
            }
            if *thin {
                // The picked curves, and the outlines (outer and holes) of picked profiles.
                let st = crate::open_meshing::session_world(s);
                let mut curves = sels(d, 0).curve_ids();
                let mut sketch = None;
                for x in sels(d, 0) {
                    if let Sel::Profile { sketch: id, index } = x
                        && let Some(p) = st.sketch(*id).and_then(|ss| ss.profiles.get(*index))
                    {
                        sketch = Some(*id);
                        curves.extend(p.curve_ids());
                    }
                }
                let mut seen = std::collections::BTreeSet::new();
                curves.retain(|c| seen.insert(c.clone()));
                // A picked profile's sketch, or the edited extrude's, when it has every curve.
                let edited = d.editing.and_then(|(id, _)| s.doc.feature(id)).and_then(|f| match f.kind {
                    FeatureKind::Extrude { sketch, .. } => Some(sketch),
                    _ => None,
                });
                let has_all = |id: u64| curves.iter().all(|c| st.sketch(id).is_some_and(|ss| ss.sketch.curve_index(c).is_some()));
                let sketch = match sketch.or(edited.map(u64::from)) {
                    Some(id) if has_all(id) => id,
                    _ => picks_sketch(app, sels(d, 0), None).ok_or("the curves must be in one sketch")?,
                };
                let mut wall_params = json!({"sketch": sketch, "thin": true, "curves": curves, "thickness": wall, "side": WALL_SIDES.get(*wall_side).copied().unwrap_or("center")});
                if *wall_side == 3 {
                    wall_params["thickness2"] = json!(wall2);
                }
                return Ok(vec![("solid.extrude".to_string(), with(wall_params))]);
            }
            let mut out = Vec::new();
            let (sketch, idx) = profiles();
            let profile = (!sketch.is_null()).then(|| ("solid.extrude".to_string(), with(json!({"sketch": sketch, "profiles": idx}))));
            // A new extrude runs its picked faces before its profiles: the profiles' extrude can
            // cover a picked face, which is then gone when its own extrude looks for it (#3926).
            // An edit rebuilds the profiles' extrude, so that one stays first.
            let faces_first = d.editing.is_none();
            if !faces_first {
                out.extend(profile.clone());
            }
            // Planar faces of one body go in one command: coplanar ones share a sketch and
            // Boolean, the others extrude each from the body as picked (#11492). Faces of
            // several bodies or a curved face keep their original order and face-body scope.
            let state = crate::open_meshing::session_world(s);
            let mut one_body: Option<(String, Vec<Value>)> = None;
            let mut together = true;
            for pick in sels(d, 0) {
                let Sel::Face { body, index, point } = pick else { continue };
                let Some(source) = state.body(body) else { return Err("selected body disappeared".into()) };
                if source.body.planar_face(*index).is_none() {
                    together = false;
                    break;
                }
                match &mut one_body {
                    Some((name, points)) if name == body => points.push(pt(*point)),
                    Some(_) => {
                        together = false;
                        break;
                    }
                    None => one_body = Some((body.clone(), vec![pt(*point)])),
                }
            }
            if together
                && let Some((body, points)) = one_body
                && points.len() > 1
            {
                out.push(("solid.extrude".to_string(), with(json!({"faces": points, "face_body": body}))));
                if faces_first {
                    out.extend(profile);
                }
                return Ok(out);
            }
            for pick in sels(d, 0) {
                if let Sel::Face { body, point, .. } = pick {
                    out.push(("solid.extrude".to_string(), with(json!({"face": pt(*point), "face_body": body}))));
                }
            }
            if faces_first {
                out.extend(profile);
            }
            return Ok(out);
        }
        Kind::Revolve { angle, operation, axis: stored_axis } => {
            need(0, "profiles")?;
            let (mut sketch, mut idx) = profiles();
            if let Some(id) = sels(d, 0).iter().find_map(|sel| match sel {
                Sel::Feature { id } => Some(*id),
                _ => None,
            }) {
                sketch = json!(id);
                idx = json!("all");
            }
            // A sketch line is kept by id only when that id on the profile sketch is the
            // highlighted line. Ids repeat across sketches (#3726); the highlight and the angle
            // handle follow the pick's sketch, and a bare id would revolve about whatever line
            // the profile sketch happens to number the same.
            let axis = match sels(d, 1).first() {
                Some(pick) => selected_axis_param(app, pick, sketch.as_u64())?,
                None => stored_axis.clone().ok_or("select an axis")?,
            };
            if idx == json!("all") {
                let id = sketch.as_u64().ok_or("select profiles first")?;
                let state = crate::open_meshing::session_world(s);
                let mut ss = state.sketch(id).cloned().ok_or("select profiles first")?;
                let axis_ref = match sels(d, 1).first() {
                    Some(Sel::SketchCurve { id, sketch }) => solidcraft_engine::doc::AxisRef::SketchLine { curve: id.clone(), sketch: *sketch },
                    _ => return Err("select profiles first".into()),
                };
                solidcraft_engine::doc::revolve_axis_profiles(&mut ss, solidcraft_engine::doc::SketchId(id), &axis_ref);
                if ss.profiles.is_empty() {
                    return Err("select profiles first".into());
                }
            }
            let mut p = json!({"axis": axis, "angle": angle, "operation": OPS.get(*operation).copied().unwrap_or("new")});
            // A planar body face revolves like a profile (#2747); profiles win when both are picked.
            let face = sels(d, 0).iter().find_map(|x| match x {
                Sel::Face { body, point, .. } => Some((body, point)),
                _ => None,
            });
            match face {
                Some((body, point)) if sketch.is_null() => {
                    p["face"] = pt(*point);
                    p["face_body"] = json!(body);
                }
                _ => {
                    p["sketch"] = sketch;
                    p["profiles"] = idx;
                }
            }
            if to_object_on(&d.inputs) {
                p["to"] = to_object_point(&d.inputs).ok_or("select the object to turn to")?;
                // The To Object an edit opened with, a plane or face the pick only shows as a point,
                // keeps its reference when the pick is unchanged.
                if let Some(kept) = d.extra.get(REVOLVE_TO_FACE).filter(|k| k.get("shown") == Some(&p["to"])).and_then(|k| k.get("send")) {
                    p["to"] = kept.clone();
                }
            }
            ("solid.revolve", p)
        }
        Kind::Fillet { radius, chamfer, ctype, distance2, angle, flip, setback, chain } => {
            need(0, "edges")?;
            // Tangent Chain unticked: the command rounds the picked edges alone, not their chains
            // (#15939). An edited feature's saved choice rides in `extra` until the box is changed.
            let lone_edges = !*chain && !d.extra.contains_key("tangent_chain");
            let st = crate::open_meshing::session_world(s);
            // Faces stand for all their edges. Picks on several bodies are split per body below (#12453).
            let edges: Vec<Value> = edges_by_body(s, sels(d, 0)).into_iter().flat_map(|(_, pts)| pts).map(pt).collect();
            if *chamfer {
                let mut p = with_single_body(json!({"edges": edges, "distance": radius}), sels(d, 0));
                match *ctype {
                    1 => p["distance2"] = json!(distance2),
                    2 => p["angle"] = json!(angle),
                    _ => {}
                }
                if *ctype > 0 && *flip {
                    p["flip"] = json!(true);
                }
                if lone_edges {
                    p["tangent_chain"] = json!(false);
                }
                if let Some(corner) = dense::chamfer_corner_param(&d.extra, *ctype == 0) {
                    p["corner"] = json!(corner);
                }
                ("solid.chamfer", p)
            } else {
                let style = d.extra.get("type").and_then(Value::as_str);
                let sizes = if style == Some("two_distance") {
                    json!({"edges": edges, "distance": radius, "distance2": distance2, "flip": flip})
                } else {
                    json!({"edges": edges, "radius": radius})
                };
                let mut p = with_single_body(sizes, sels(d, 0));
                fillet_face_params(s, &mut p, sels(d, 0), None)?;
                // A face pick stands for edges the command finds itself: no radius per edge then.
                if p.get("faces").is_none()
                    && let Some(radii) = kept_edge_radii(d, radius, lone_edges, &p["edges"])
                {
                    p["edge_radii"] = radii;
                }
                if lone_edges {
                    p["tangent_chain"] = json!(false);
                }
                if matches!(style, Some("variable" | "spline")) {
                    // The start radius goes at one end of the first edge (Swap Ends: the other).
                    let ends = sels(d, 0).iter().find_map(|x| match x {
                        Sel::Edge { body, index, .. } => {
                            st.body(body).and_then(|b| b.mesh().edges.get(*index).and_then(|e| Some((*e.first()?, *e.last()?))))
                        }
                        _ => None,
                    });
                    let swap = d.extra.get("swap_ends").and_then(Value::as_bool).unwrap_or(false);
                    if let Some((a, b)) = ends {
                        p["start"] = pt(if swap { b } else { a });
                    }
                    let mids = mid_points(&d.extra);
                    if style == Some("variable") && !mids.is_empty() {
                        p["mid"] = json!(mids.iter().map(|(t, r)| json!([t, r])).collect::<Vec<_>>());
                        if d.extra.get("smooth").and_then(Value::as_bool).unwrap_or(false) {
                            p["smooth"] = json!(true);
                        }
                    }
                }
                // A smooth patch's setback, typed once, goes to each of the dialog's corners; not
                // typed (or emptied), the command sets them back by its default (1.5 × the radius).
                if d.extra.get("corner").and_then(Value::as_str) == Some("g2")
                    && dense::fillet_option_applies(&d.extra, "corner")
                    && let Some(setback) = setback.as_deref().map(str::trim).filter(|s| !s.is_empty())
                {
                    let corners = fillet_corners(s, sels(d, 0));
                    if !corners.is_empty() {
                        p["setbacks"] = Value::Array(corners.into_iter().map(|v| json!({"vertex": pt3(v), "distance": setback})).collect());
                    }
                }
                ("solid.fillet", p)
            }
        }
        Kind::Shell { .. } => {
            let picks = sels(d, 0);
            let face_sels: Vec<_> = picks.iter().filter(|s| matches!(s, Sel::Face { .. })).collect();
            let body_names: Vec<_> = picks.iter().filter_map(|s| if let Sel::Body { name } = s { Some(name.as_str()) } else { None }).collect();
            // A body alone (no faces): a closed hollow (#794, #4009). Faces still open the shell.
            let p = if face_sels.is_empty() {
                need(0, "faces to remove, or a body for a closed hollow")?;
                match body_names.as_slice() {
                    [name] => json!({"faces": [], "body": name}),
                    [] => return Err("select faces to remove, or a body for a closed hollow".into()),
                    _ => return Err("select one body for a closed hollow".into()),
                }
            } else {
                let mut p = json!({"faces": face_points(0)});
                // The picked faces' body: a point alone may name a flush face of another body (#4555).
                // A Browser body pick with faces scopes them when they all sit on that body.
                if let [name] = body_names.as_slice() {
                    if face_sels.iter().any(|s| matches!(s, Sel::Face { body, .. } if body != name)) {
                        return Err("the faces are on a different body than the one picked".into());
                    }
                    p["body"] = json!(name);
                } else {
                    let mut bodies = face_sels.iter().filter_map(|s| if let Sel::Face { body, .. } = s { Some(body.as_str()) } else { None });
                    if let Some(first) = bodies.next()
                        && bodies.all(|b| b == first)
                    {
                        p["body"] = json!(first);
                    }
                }
                p
            };
            ("solid.shell", p)
        }
        Kind::Dome { .. } => {
            need(0, "the face")?;
            let [Sel::Face { body, .. }] = sels(d, 0) else { return Err("pick one planar face".into()) };
            let Some(point) = face_points(0).into_iter().next() else { return Err("pick one planar face".into()) };
            ("solid.dome", json!({"body": body, "face": point}))
        }
        Kind::VertexChamfer { distance2, distance3, .. } => {
            let (mut body, mut vertices) = (None, Vec::new());
            for pick in sels(d, 0) {
                let Sel::Vertex { body: other, point } = pick else { continue };
                if body.is_some_and(|body| body != other) {
                    return Err("Select vertices from one body only for Vertex Chamfer.".into());
                }
                body = Some(other);
                vertices.push(*point);
            }
            if vertices.is_empty() {
                return Err(tr!("ui.vertex_chamfer_needs_vertices").to_string());
            }
            if vertices.len() > 1000 {
                return Err(format!("Vertex Chamfer takes at most 1000 vertices ({} selected).", vertices.len()));
            }
            let mut p = json!({"vertices": vertices});
            if let Some(body) = body.filter(|body| !body.is_empty()) {
                p["body"] = json!(body);
            }
            put(&mut p, &[("distance2", distance2), ("distance3", distance3)]);
            ("solid.vertex_chamfer", p)
        }
        Kind::Draft { .. } => {
            need(0, "faces")?;
            let Some(Sel::Face { body, .. }) = sels(d, 0).first() else { return Err("select faces first".into()) };
            if sels(d, 0).iter().any(|pick| !matches!(pick, Sel::Face { body: other, .. } if other == body)) {
                return Err("pick faces of one body".into());
            }
            let neutral = match d.extra.get("neutral") {
                Some(saved) => saved.clone(),
                None => {
                    need(1, "the neutral plane")?;
                    plane_value(s, sels(d, 1).first()).ok_or("the neutral plane must be a plane or a planar face")?
                }
            };
            ("solid.draft", json!({"body": body, "faces": face_points(0), "neutral": neutral}))
        }
        Kind::PartingDraft { angle, enlarge, split, pos_name, neg_name } => {
            // An explicit plane kept from the feature being edited, until another is picked.
            let plane = match d.extra.get("plane") {
                Some(saved) => saved.clone(),
                None => {
                    need(0, "the parting plane")?;
                    parting_draft_picked_plane(app, &d.inputs, d.editing.map(|(id, _)| id))
                        .ok_or("the parting plane must be a plane or a planar face")?
                }
            };
            let mut p = json!({"plane": plane, "angle": angle, "method": if *enlarge { "enlarge" } else { "shrink" }});
            let target = sels(d, 1).body_names().first().cloned();
            if let Some(body) = &target {
                p["body"] = json!(body);
            }
            // Keep undrafted holds faces of the body being drafted only: a face of another body
            // there (one touching it) would be taken as the drafted body's face at that point.
            let drafted = target.or_else(|| match s.model.state().bodies.as_slice() {
                [only] => Some(only.name.clone()),
                _ => None,
            });
            if let Some(drafted) = drafted
                && sels(d, 2).iter().any(|x| matches!(x, Sel::Face { body, .. } if *body != drafted))
            {
                return Err("Keep undrafted: pick faces of the body being drafted".into());
            }
            // Keep undrafted: the faces left exactly as drawn.
            let kept = face_points(2);
            if !kept.is_empty() {
                p["exclude"] = json!(kept);
            }
            if *split {
                p["split"] = json!(true);
                // A name left empty takes the default, `<body> (pos)` or `<body> (neg)`.
                let (pos, neg) = (pos_name.trim(), neg_name.trim());
                if !pos.is_empty() || !neg.is_empty() {
                    p["body_names"] = json!([pos, neg]);
                }
            }
            ("solid.parting_draft", p)
        }
        Kind::Mirror => {
            need(0, "objects")?;
            let plane = match d.extra.get("plane") {
                Some(saved) => saved.clone(),
                None => {
                    need(1, "the mirror plane")?;
                    let target = d.editing.and_then(|(id, _)| s.doc.feature(id)).map(|f| f.component).unwrap_or(s.active_component);
                    match sels(d, 1).first() {
                        Some(sel @ Sel::Face { .. }) => crate::sketch_attachment_ui::face_plane(app, sel),
                        Some(Sel::Plane { name, feature }) => {
                            Some(shown_origin_plane_for(app, name, target).unwrap_or_else(|| json!(Sel::pick_key(name, *feature))))
                        }
                        sel => plane_value(s, sel),
                    }
                    .ok_or("the mirror plane must be a plane or a planar face")?
                }
            };
            let mut p = json!({"plane": plane});
            if d.pattern_uses_components() {
                // Each picked placement is mirrored itself, whichever of its component it is.
                let ids: Vec<String> =
                    sels(d, 0).iter().filter_map(|x| if let Sel::Occurrence { path } = x { path.last().map(u64::to_string) } else { None }).collect();
                p["components"] = json!(ids);
            } else {
                pattern_objects(s, sels(d, 0), false, &mut p);
            }
            ("solid.mirror", p)
        }
        Kind::PatternRect { count, spacing, count2, spacing2, extent, extent2, list, list2 } => {
            need(0, "objects")?;
            let kept = d.extra.get("dir1").and_then(|v| serde_json::from_value::<[f64; 3]>(v.clone()).ok()).map(|a| Vec3::new(a[0], a[1], a[2]));
            let d1 = match (sels(d, 1).first(), kept) {
                (Some(x), _) => picked_axis(app, x).ok_or("the direction must be an axis, a sketch line or a straight edge")?.1,
                (None, Some(k)) => k,
                (None, None) => return Err("select a direction (an axis, a sketch line or a straight edge) first".into()),
            };
            let mut p = json!({"dir1": pt(d1)});
            // Each direction sends the values its distance type uses (#8523); the command keeps
            // a count or spacing it works out, so switching back shows what the copies had.
            let (distance1, distance2) = (pattern_distance(&d.extra, 0), pattern_distance(&d.extra, 1));
            if !pattern_reference_params(app, d, &mut p, 0, count)? {
                pattern_values(&s.doc, &mut p, "1", distance1, (count, spacing, extent, list));
            }
            pattern_objects(s, sels(d, 0), edits_components(d, s), &mut p);
            let kept2 = d.extra.get("dir2").and_then(|v| serde_json::from_value::<[f64; 3]>(v.clone()).ok()).map(|a| Vec3::new(a[0], a[1], a[2]));
            let d2 = match sels(d, 2).first() {
                Some(x) => Some(picked_axis(app, x).ok_or("the second direction must be an axis, a sketch line or a straight edge")?.1),
                None => kept2,
            };
            if let Some(d2) = d2 {
                p["dir2"] = pt(d2);
                if !pattern_reference_params(app, d, &mut p, 1, count2)? {
                    pattern_values(&s.doc, &mut p, "2", distance2, (count2, spacing2, extent2, list2));
                }
            } else if d.pattern_reference_input(1).is_some() {
                return Err(tr!("ui.pattern_reference_direction_2").into());
            }
            ("solid.pattern.rectangular", p)
        }
        Kind::PatternCirc { count, angle } => {
            need(0, "objects")?;
            let axis = match sels(d, 1).first() {
                None if d.extra.contains_key("axis") => d.extra.get("axis").cloned().unwrap_or(Value::Null),
                // A sketch line by reference, so the pattern follows the line when its sketch or
                // parameters change (#33822).
                Some(line @ Sel::SketchCurve { .. }) if round_axis(&app.session, line).is_none() => construct_ref(app, line)?,
                Some(x) => kept_straight_edge_axis(app, d, x).map_or_else(|| axis_param(app, x), Ok)?,
                None => return Err("select an axis".into()),
            };
            let mut p = json!({"axis": axis, "count": count, "angle": angle});
            pattern_objects(s, sels(d, 0), edits_components(d, s), &mut p);
            ("solid.pattern.circular", p)
        }
        Kind::Loft { operation, rail_fit, rail_type, tip, continuity } => {
            need(0, "profiles of two or more sketches, or flat faces of bodies")?;
            // Sections follow the picks. Profiles picked one after another in one sketch are one
            // section, such as both halves of a split outline (#11720); a later return to that
            // sketch is a section of its own, so a loft can go there and back (#8221). A sketch
            // point is a section of its own, an apex the loft closes to (#4830).
            let mut sections: Vec<Value> = Vec::new();
            let (mut profile_sketches, mut apexes, mut faces) = (Vec::new(), 0, 0);
            for x in sels(d, 0) {
                match x {
                    Sel::Profile { sketch, index } => {
                        let last = sections.last_mut().filter(|sec| sec.get("sketch").and_then(Value::as_u64) == Some(*sketch));
                        match last.and_then(|sec| sec.get_mut("profiles")).and_then(Value::as_array_mut) {
                            Some(profiles) => {
                                let index = json!(index);
                                if !profiles.contains(&index) {
                                    profiles.push(index);
                                }
                            }
                            None => sections.push(json!({"sketch": sketch, "profiles": [index]})),
                        }
                        profile_sketches.push(*sketch);
                    }
                    Sel::SketchPoint { id } => {
                        if let Some((sk, point)) = id.split_once(':').and_then(|(sk, point)| Some((sk.parse::<u64>().ok()?, point))) {
                            let mut section = json!({"sketch": sk, "point": point});
                            // Pointed is the command's default, and stays out of the parameters.
                            if *tip == 1 {
                                section["tip"] = json!("tangent");
                            }
                            sections.push(section);
                            apexes += 1;
                        }
                    }
                    // A planar body face is a section of its own, as in Extrude (#21216).
                    Sel::Face { body, point, .. } => {
                        sections.push(json!({"face": pt(*point), "body": body}));
                        faces += 1;
                    }
                    _ => {}
                }
            }
            profile_sketches.sort_unstable();
            profile_sketches.dedup();
            if profile_sketches.len() + apexes + faces < 2 {
                return Err("pick profiles in two or more sketches or flat faces of bodies, or a profile and a sketch point".into());
            }
            let count = sections.len();
            let mut p = json!({"sections": sections, "operation": OPS.get(*operation).copied().unwrap_or("new")});
            let rails: Vec<&[Sel]> = (1..targets::own_inputs_end(&d.inputs)).map(|i| sels(d, i)).collect();
            crate::dialogs_sweep::rail_params(app, *rail_fit, &rails, &mut p)?;
            if crate::dialogs_sweep::is_centerline(*rail_type) {
                crate::dialogs_sweep::rails_as_centerline(&mut p)?;
            }
            // Connectors and end leaves set with the canvas handles (#16528).
            crate::loft_handles::shape_params(&d.extra, count, &mut p);
            // Each end's continuity, as the dialog shows it (#20545).
            p["continuity"] = json!(continuity.map(solidcraft_engine::kernel::Continuity::as_str));
            ("solid.loft", p)
        }
        Kind::Sweep { operation, opts } => {
            need(0, "profiles or a planar face")?;
            need(1, "the path")?;
            let (sketch, idx) = profiles();
            // A planar body face is the profile, as in Extrude and Revolve; a profile wins when
            // both are picked.
            let face = sketch
                .is_null()
                .then(|| {
                    sels(d, 0).iter().find_map(|x| match x {
                        Sel::Face { body, point, .. } => Some((body.clone(), *point)),
                        _ => None,
                    })
                })
                .flatten();
            let mut p = match face {
                Some((body, point)) => {
                    json!({"face": pt(point), "face_body": body, "operation": OPS.get(*operation).copied().unwrap_or("new")})
                }
                None => json!({"sketch": sketch, "profiles": idx, "operation": OPS.get(*operation).copied().unwrap_or("new")}),
            };
            // The path is a chain of a body's edges or the curves of a sketch (#2216).
            if let Some((body, edges)) = crate::dialogs_sweep::edge_path(sels(d, 1))? {
                p["path_body"] = json!(body);
                p["path_edges"] = json!(edges);
            } else {
                // Each curve's sketch, resolved one pick at a time: the path may join the curves
                // of several sketches (#16168), so a pick in another sketch is saved with that
                // sketch. A pick whose sketch cannot be resolved still refuses the path. A pick
                // whose sketch no longer holds the curve is stale (the curve was deleted or
                // renamed there): it is left out, so the path can be picked again (#17550).
                let st = crate::open_meshing::session_world(s);
                let mut resolved: Vec<(String, u64)> = Vec::new();
                for sel in sels(d, 1) {
                    let Sel::SketchCurve { id, sketch: named } = sel else { continue };
                    if let Some(sk) = named
                        && !sketch_holds_curve(&st, *sk, id)
                    {
                        continue;
                    }
                    let sk = picks_sketch(app, std::slice::from_ref(sel), sketch.as_u64()).ok_or("the path curves must be in one sketch")?;
                    resolved.push((id.clone(), sk));
                }
                let Some(&(_, path_sketch)) = resolved.first() else { return Err("the path curves must be in one sketch".into()) };
                let path: Vec<Value> =
                    resolved.into_iter().map(|(id, sk)| if sk == path_sketch { json!(id) } else { json!({"sketch": sk, "curve": id}) }).collect();
                p["path_sketch"] = json!(path_sketch);
                p["path"] = json!(path);
            }
            crate::dialogs_sweep::params(app, opts, sels(d, 2).first(), &[sels(d, 3), sels(d, 4)], &mut p)?;
            ("solid.sweep", p)
        }
        Kind::OffsetPlane { .. } => {
            let base = match d.extra.get("base") {
                Some(saved) => saved.clone(),
                None => {
                    need(0, "a plane")?;
                    match sels(d, 0).first() {
                        Some(Sel::Plane { name, feature }) => shown_origin_plane(app, name).unwrap_or_else(|| json!(Sel::pick_key(name, *feature))),
                        // "Use fixed plane" chosen for this face: its plane as it is now (#29494).
                        Some(face @ Sel::Face { .. }) if plane_face_fixed(d) => {
                            let mut base = plane_arg(app, Some(face))?;
                            base["fixed"] = json!(true);
                            base
                        }
                        pick => plane_arg(app, pick)?,
                    }
                }
            };
            let mut p = match offset_through_point(d) {
                // A null `offset` keeps the descriptor's distance out: the plane goes through the point.
                Some(point) => {
                    // Keep the saved reference until the point is cleared or replaced.
                    let through = match d.extra.get("through") {
                        Some(saved) => saved.clone(),
                        None => construct_ref(app, point)?,
                    };
                    json!({"base": base, "through": through, "offset": null})
                }
                // A null `through` keeps a saved snap point (`extra`) out: the plane is at the distance.
                None => json!({"base": base, "through": null}),
            };
            // An older face plane, its face still picked: its origin stays where it was.
            if let Some(kept) = d.extra.get("keep_origin")
                && sels(d, 0).first().and_then(|x| serde_json::to_value(x).ok()).as_ref() == Some(kept)
            {
                p["centred"] = json!(false);
            }
            ("construct.plane.offset", p)
        }
        Kind::MeshConvert { tolerance, method, repair } => {
            need(0, "the mesh body")?;
            let body = match sels(d, 0).first() {
                Some(Sel::Body { name }) => name.clone(),
                _ => return Err("pick the mesh body to convert".into()),
            };
            let method = MESH_CONVERT_METHODS.get(*method).map_or("standard", |(_, value)| value);
            // `repair` only when ticked: off is the command's default, so the call is as before.
            let mut params = json!({"body": body, "tolerance": tolerance, "method": method});
            if *repair {
                params["repair"] = json!(true);
            }
            ("mesh.convert", params)
        }
        Kind::MeshReduce { mode, count, percentage } => {
            need(0, "the mesh body")?;
            let body = match sels(d, 0).first() {
                Some(Sel::Body { name }) => name.clone(),
                _ => return Err("pick the mesh body to reduce".into()),
            };
            if *mode == 0 {
                let value = percentage.trim().parse::<f64>().map_err(|_| "enter a retained percentage between 0 and 100")?;
                if !value.is_finite() || value <= 0.0 || value >= 100.0 {
                    return Err("enter a retained percentage between 0 and 100".into());
                }
                ("mesh.reduce", json!({"body": body, "percentage": value}))
            } else {
                let value = count.trim().parse::<usize>().map_err(|_| "enter a positive triangle count")?;
                if value == 0 {
                    return Err("enter a positive triangle count".into());
                }
                ("mesh.reduce", json!({"body": body, "triangle_count": value}))
            }
        }
        Kind::MeshSectionStack { from, to, spacing, extrude } => {
            need(0, "the mesh body")?;
            need(1, "the first plane")?;
            let body = match sels(d, 0).first() {
                Some(Sel::Body { name }) => name.clone(),
                _ => return Err("pick the mesh body to cut".into()),
            };
            let plane = plane_arg(app, sels(d, 1).first())?;
            let mut p = json!({"body": body, "plane": plane, "spacing": spacing, "extrude": extrude});
            // Left empty, an end is the body's own along the plane's normal.
            for (key, value) in [("from", from), ("to", to)] {
                if !value.trim().is_empty() {
                    p[key] = json!(value);
                }
            }
            ("mesh.section_stack", p)
        }
        Kind::Midplane => {
            need(0, "the first plane")?;
            need(1, "the second plane")?;
            let a = plane_arg(app, sels(d, 0).first())?;
            let b = plane_arg(app, sels(d, 1).first())?;
            ("construct.plane.midplane", json!({"a": a, "b": b}))
        }
        Kind::Construct { command, keys, t, chain, other_side, .. } => {
            let mut p = serde_json::Map::new();
            for (i, key) in keys.iter().enumerate() {
                let input = d.inputs.get(i).map_or("", |inp| inp.label);
                if d.inputs.get(i).is_some_and(|inp| inp.multi) {
                    // A list parameter takes everything picked: two points or twenty, in any order.
                    let picked = sels(d, i);
                    if picked.len() < 2 {
                        return Err(format!("pick two or more {}", input.to_lowercase()));
                    }
                    // An edited list's rows still picked keep their saved references.
                    let mut saved = saved_rows(d, key);
                    let refs = picked
                        .iter()
                        .map(|sel| match saved.iter().position(|(shown, _)| shown == sel) {
                            Some(row) => Ok(saved.remove(row).1),
                            None => construct_ref(app, sel),
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    p.insert((*key).to_string(), Value::Array(refs));
                    continue;
                }
                // A saved reference that no chip can show is still the input's value
                // (`stored_input_reference_key`): it is kept until a new pick replaces it.
                let Some(sel) = sels(d, i).first() else {
                    let Some(saved) = d.extra.get(*key) else { return Err(format!("pick the {}", input.to_lowercase())) };
                    p.insert((*key).to_string(), saved.clone());
                    continue;
                };
                p.insert(
                    (*key).to_string(),
                    match d.extra.get(*key) {
                        Some(saved) => saved.clone(),
                        None => construct_ref(app, sel)?,
                    },
                );
            }
            if let Some(t) = t {
                p.insert("t".into(), json!(t));
            }
            if *chain == Some(true) {
                p.insert("chain".into(), json!(true));
            }
            if *other_side == Some(true) {
                p.insert("other_side".into(), json!(true));
            }
            (*command, Value::Object(p))
        }
        Kind::ConstructAuto { .. } => return Err(auto::refusal(d)),
        Kind::PathPlane { t, sketch, chain, lie_along } => {
            need(0, "a path")?;
            let path = match sels(d, 0).first() {
                Some(Sel::SketchCurve { id, sketch: Some(named) }) => json!({"sketch": named, "curve": id}),
                Some(Sel::SketchCurve { id, .. }) => {
                    let st = crate::open_meshing::session_world(&app.session);
                    let matches: Vec<u64> = st
                        .sketches
                        .iter()
                        .filter(|ss| ss.sketch.curve_index(id).is_some() || ss.sketch.wire_index(id).is_some())
                        .map(|ss| ss.feature)
                        .collect();
                    let source = match sketch {
                        Some(source) if matches.contains(source) => *source,
                        None if matches.len() == 1 => *matches.first().ok_or("pick a path")?,
                        _ => return Err("pick the path in the viewport to identify its source sketch".into()),
                    };
                    json!({"sketch": source, "curve": id})
                }
                Some(Sel::Edge { point, .. }) => d.extra.get("path").cloned().unwrap_or_else(|| json!({"edge": pt(*point)})),
                _ => return Err("pick a sketch curve or model edge".into()),
            };
            let mut p = json!({"path": path, "t": t});
            if *chain {
                p["chain"] = json!(true);
            }
            if *lie_along {
                p["orientation"] = json!("along");
            }
            ("construct.plane.along_path", p)
        }
        Kind::AnglePlane { direction_only, .. } if one_line_angle_plane(s, d) => angle_plane_from_line(app, d, *direction_only)?,
        Kind::TangentPlane { .. } => {
            need(0, "a curved face")?;
            let face = construct_ref(app, sels(d, 0).first().ok_or("pick a curved face")?)?;
            let mut p = match sels(d, 1).first() {
                Some(reference) => json!({"face": face, "reference": plane_arg(app, Some(reference))?}),
                // A null `angle` keeps the descriptor's angle out: it turns the plane from a reference.
                None => json!({"face": face, "angle": null}),
            };
            // A reopened plane keeps its saved point until another is picked.
            match (d.extra.get("point"), sels(d, 2).first()) {
                (Some(saved), _) => p["point"] = saved.clone(),
                (None, Some(at)) => p["point"] = construct_ref(app, at)?,
                (None, None) => {}
            }
            ("construct.plane.tangent", p)
        }
        Kind::AnglePlane { direction_only, through_axis, .. } => {
            // With no plane picked, a body edge as the axis is enough: the command measures the
            // angle from a flat face along the edge (#20233).
            // An edited plane made from a fixed plane keeps it until another Plane is picked (#29494).
            let saved_base = d.extra.get("base").filter(|_| sels(d, 0).is_empty()).cloned();
            let edge_only = saved_base.is_none() && sels(d, 0).is_empty() && matches!(sels(d, 1).first(), Some(Sel::Edge { .. }));
            let axis_only = one_axis_angle_plane(s, d).is_some();
            if axis_only && *direction_only {
                return Err("pick a plane: Use axis direction only projects the axis onto it".into());
            }
            let needs_base = !edge_only && !axis_only;
            if needs_base && saved_base.is_none() {
                need(0, "a plane")?;
            }
            let axis = match sels(d, 1).first() {
                // The edge itself, so the command finds the face along it and the plane follows
                // the edge (`axis_param` gives a straight edge as a fixed line).
                Some(Sel::Edge { point, .. }) if edge_only => json!({"edge": pt(*point)}),
                // A sketch line by reference, so the plane follows the line when its sketch
                // changes (#28545): as a fixed line it stayed where the line had been. A sketch
                // circle or arc has no line; its axis goes on as before.
                Some(line @ Sel::SketchCurve { .. }) if round_axis(&app.session, line).is_none() => construct_ref(app, line)?,
                Some(x) => axis_param(app, x)?,
                None => d.extra.get("axis").cloned().ok_or("pick an axis")?,
            };
            let mut p = json!({"axis": axis, "direction_only": direction_only});
            if needs_base {
                p["base"] = match saved_base {
                    Some(saved) => saved,
                    None => plane_arg(app, sels(d, 0).first())?,
                };
                // "Use fixed plane" chosen for this face: its plane as it is now (#29494).
                if plane_face_fixed(d)
                    && let Some(face) = p["base"].as_object_mut()
                {
                    face.insert("fixed".into(), json!(true));
                }
                // Sent only when it applies: direction only wins, as in the dense form (#6180).
                if *through_axis && !*direction_only {
                    p["through_axis"] = json!(true);
                }
            }
            if *direction_only && let Some(pivot) = angle_pivot(d) {
                p["pivot"] = construct_ref(app, pivot)?;
            }
            ("construct.plane.at_angle", p)
        }
        Kind::Rib { web, thickness, depth, flip, normal, extend, symmetric } => {
            need(0, "open sketch curves")?;
            let curves = sels(d, 0).curve_ids();
            let sketch = picks_sketch(app, sels(d, 0), None).ok_or("the curves must be in one sketch")?;
            let mut p = json!({"sketch": sketch, "curves": curves, "thickness": thickness, "flip": flip, "extend": extend});
            if *normal {
                p["direction"] = json!("normal");
            }
            if *symmetric {
                p["symmetric"] = json!(true);
            }
            put(&mut p, &[("depth", depth)]);
            (if *web { "solid.web" } else { "solid.rib" }, p)
        }
        Kind::Emboss { offset_x, offset_y, angle, .. } => {
            need(0, "profiles")?;
            let (sketch, idx) = profiles();
            let mut p = json!({"sketch": sketch, "profiles": idx});
            if let Some(Sel::Face { body, point, .. }) = sels(d, 1).first() {
                p["face"] = pt(*point);
                p["targets"] = json!([body]);
            }
            put(&mut p, &[("offset_x", offset_x), ("offset_y", offset_y), ("angle", angle)]);
            ("solid.emboss", p)
        }
        Kind::ReplaceFace => {
            need(0, "faces to move")?;
            let mut p = with_single_body(json!({"faces": face_points(0)}), sels(d, 0));
            match (d.extra.get("target"), sels(d, 1).first()) {
                (Some(saved), _) => p["target"] = saved.clone(),
                (None, Some(Sel::Plane { name, feature })) => p["target"] = json!(Sel::pick_key(name, *feature)),
                (None, Some(Sel::Face { point, .. })) => p["target_face"] = pt(*point),
                (None, None) => {
                    need(1, "the target")?;
                }
                _ => return Err("pick a plane or planar face".into()),
            }
            ("solid.replace_face", p)
        }
        Kind::DeleteFaces { heal } => {
            need(0, "faces")?;
            ("face.delete", with_single_body(json!({"faces": face_points(0), "heal": heal}), sels(d, 0)))
        }
        Kind::Align { .. } => crate::dialogs_align::command(app, d)?,
        Kind::ScanAlign(form) => crate::dialogs_scan_align::command(app, d, form)?,
        Kind::Remove => {
            need(0, "bodies")?;
            let mut p = json!({});
            put_bodies_and_features(&mut p, sels(d, 0), "bodies", "body_features", None);
            ("solid.remove", p)
        }
        Kind::PathPattern { count, spacing, start, start_fraction, fraction } => {
            need(0, "objects")?;
            need(1, "the path")?;
            let mut p = json!({"count": count});
            put_path(app, sels(d, 1), &mut p)?;
            // A saved extent stays first-to-last distance when the quantity changes.
            p[if d.extra.contains_key("distance") { "distance" } else { "spacing" }] = json!(spacing);
            if *fraction {
                put(&mut p, &[("start_fraction", start_fraction)]);
            } else {
                put(&mut p, &[("start", start)]);
            }
            pattern_objects(s, sels(d, 0), edits_components(d, s), &mut p);
            ("solid.pattern.path", p)
        }
        Kind::SolidSweep { motion, axis, distance, angle, pitch, .. } => {
            need(0, "the tool body")?;
            let tool = sels(d, 0).body_names().into_iter().next().ok_or("pick the tool body")?;
            let named = SOLID_SWEEP_MOTIONS.get(*motion).copied().unwrap_or("path");
            let dir = match axis {
                0 => json!([1, 0, 0]),
                1 => json!([0, 1, 0]),
                // Z, and Saved direction, which the saved axis below replaces.
                _ => json!([0, 0, 1]),
            };
            // On Saved direction: the edited feature's own direction and point, as saved.
            let saved = d.extra.get(SOLID_SWEEP_SAVED_AXIS).filter(|_| *axis == SAVED_AXIS);
            let dir = saved.and_then(|v| v.get("axis")).cloned().unwrap_or(dir);
            let mut p = json!({"tool": tool, "motion": named});
            match named {
                "path" => {
                    need(1, "the path")?;
                    put_path(app, sels(d, 1), &mut p)?;
                }
                "slide" => {
                    p["direction"] = dir;
                    put(&mut p, &[("distance", distance)]);
                }
                _ => {
                    if let Some(origin) = saved.and_then(|v| v.get("origin")) {
                        p["origin"] = origin.clone();
                    }
                    p["axis"] = dir;
                    put(&mut p, &[("angle", angle)]);
                    if named == "screw" {
                        put(&mut p, &[("pitch", pitch)]);
                    }
                }
            }
            ("solid.solid_sweep", p)
        }
        Kind::Pipe { wall, hollow, .. } => {
            need(0, "the path")?;
            let mut p = json!({});
            put_path(app, sels(d, 0), &mut p)?;
            if *hollow == 1 {
                if wall.trim().is_empty() {
                    return Err("type a wall thickness for a hollow pipe".into());
                }
                put(&mut p, &[("wall", wall)]);
            }
            ("solid.pipe", p)
        }
        Kind::Stock { .. } => {
            let mut p = json!({});
            if !sels(d, 0).is_empty() {
                put_bodies_and_features(&mut p, sels(d, 0), "bodies", "body_features", None);
            }
            ("solid.bounding_solid", p)
        }
        Kind::Split { trim: true, .. } => ("solid.split_body", split_trim::params(s, d, preview)?),
        Kind::Split { trim: false, .. } if split_trim::uses_partition(d) => ("solid.split_body", split_trim::setup(s, d)?),
        Kind::Split { sheet, trim: false } => {
            need(0, "the body to split")?;
            need(1, "the splitting plane")?;
            let body = sels(d, 0).body_names().into_iter().next().unwrap_or_default();
            // A plane, a planar face's plane, or any other face (its surface extended).
            let p = match sels(d, 1).first() {
                Some(Sel::Plane { name, feature }) => json!({"body": body, "plane": Sel::pick_key(name, *feature)}),
                // A face tool with the picked faces or the whole surface body, as they are (#9305).
                Some(Sel::Face { body: b, point, .. }) if matches!(*sheet, 1 | 2) => {
                    let mode = SPLIT_SHEET_PARAMS.get(*sheet).copied().unwrap_or("extended");
                    let mut p = json!({"body": body, "tool": {"body": b, "point": pt(*point)}, "tool_sheet": mode});
                    if *sheet == 1 {
                        let others = d.inputs.iter().find(|inp| inp.label == SPLIT_TOOL_FACES).map(|inp| inp.items.as_slice()).unwrap_or_default();
                        let mut points = Vec::new();
                        for sel in others {
                            match sel {
                                Sel::Face { body: o, point, .. } if o == b => points.push(pt(*point)),
                                _ => return Err("pick the other tool faces on the splitting tool's body".into()),
                            }
                        }
                        p["tool_faces"] = json!(points);
                    }
                    if *sheet == 2 {
                        put_split_tool_bodies(d, b, None, &mut p)?;
                    }
                    p
                }
                // A whole surface body as the tool: what a face of it cutting with the whole
                // surface body makes, found by a point on its first face.
                Some(Sel::Body { name: b }) => {
                    if let Some(why) = split_tool_body_refusal(s, &d.inputs, b) {
                        return Err(why);
                    }
                    let world = crate::open_meshing::session_world(s);
                    let tool = world.body(b).ok_or_else(|| format!("no body `{b}`"))?;
                    let point = split_tool_body_point(tool).ok_or_else(|| tr!("ui.split_body.tool_body_no_face", body = b))?;
                    let mut p = json!({"body": body, "tool": {"body": b, "point": pt(point)}, "tool_sheet": "body"});
                    put_split_tool_bodies(d, b, None, &mut p)?;
                    p
                }
                // An upstream feature whose live surface bodies cut as whole sheets.
                Some(Sel::Feature { id }) => {
                    let mut p = json!({"body": body, "tool_sheet": "body"});
                    put_split_tool_bodies(d, "", Some(*id), &mut p)?;
                    p
                }
                Some(Sel::Face { body: b, index, point }) => {
                    let planar = planar_face(s, b, *index);
                    let kept = d.extra.get("split_tool_mode").filter(|v| v["body"] == *b && v["index"] == *index);
                    let exact = crate::open_meshing::session_world(s).body(b).is_some_and(|body| body.body.planar_face(*index).is_some());
                    // A saved explicit plane stays fixed until the tool is picked again.
                    if let Some(plane) = kept.and_then(|v| v.get("fixed_plane")) {
                        json!({"body": body, "plane": plane})
                    // Existing display-only planar fallbacks keep their fixed plane.
                    } else if let Some((_, n)) = planar.filter(|_| kept.is_none() && !exact) {
                        json!({"body": body, "plane": {"origin": pt(*point), "normal": pt(n)}})
                    } else {
                        // An unchanged saved surface tool keeps its mode even when it is planar.
                        let tool_plane = kept.and_then(|v| v["plane"].as_bool()).unwrap_or(planar.is_some());
                        json!({"body": body, "tool": {"body": b, "point": pt(*point)}, "tool_plane": tool_plane})
                    }
                }
                // A sketch curve, in the sketch it was picked in (#1552): a straight line splits as
                // its plane, any other curve as the sheet it sweeps. The further curves of a
                // chain an edited Split Body holds stay while the same curve is the tool.
                Some(Sel::SketchCurve { id, sketch: named }) => {
                    let picked = named.or_else(|| d.extra.get("tool_sketch").and_then(Value::as_u64));
                    let st = crate::open_meshing::session_world(s);
                    let holding: Vec<u64> = st.sketches.iter().filter(|ss| ss.sketch.curve_index(id).is_some()).map(|ss| ss.feature).collect();
                    let sketch = match picked {
                        Some(k) if holding.contains(&k) => k,
                        None if holding.len() == 1 => holding.first().copied().ok_or("pick a sketch curve")?,
                        _ => return Err("pick the sketch curve in the viewport".into()),
                    };
                    let mut p = json!({"body": body, "sketch": sketch, "line": id});
                    if let Some(chain) = d.extra.get("tool_curves").filter(|c| c["sketch"] == json!(sketch) && c["line"] == json!(id)) {
                        if chain["curves"].as_array().is_some_and(|c| !c.is_empty()) {
                            p["curves"] = chain["curves"].clone();
                        }
                        if chain["extend"] == json!(false) {
                            p["extend"] = json!(false);
                        }
                    }
                    p
                }
                _ => return Err("pick a plane, a face or a sketch curve".into()),
            };
            ("solid.split_body", p)
        }
        Kind::EditInk(edit) => (crate::brush_3d::EDIT, edit.params().ok_or_else(|| tr!("sketch.brush_3d.style_required"))?),
        Kind::ScaleInk { strokes, factor } => {
            let factor = ink_scale_factor(app, factor)?;
            (crate::brush_3d::SCALE, json!({"strokes": strokes, "factor": factor}))
        }
        Kind::Scale { .. } => {
            need(0, "bodies")?;
            let mut p = json!({});
            put_bodies_and_features(&mut p, sels(d, 0), "bodies", "body_features", None);
            // What it scales about is saved as a reference, found again each time the design
            // updates, so it follows the features before it: the picked base point; else what an
            // edited Scale keeps (from `extra`); else the bodies' centre, so a new Scale grows
            // them in place, not away from the origin. A face stands for its centre: a hole's or
            // shaft's round end, a flat face's middle. A pick that gives no point (a sphere's or
            // torus's face) is refused, not swapped for another point the user didn't pick.
            match sels(d, 1).first() {
                Some(x) => {
                    if matches!(x, Sel::Face { .. }) && crate::dialogs_assembly::snap_of(s, x).is_none() {
                        return Err("This face has no centre to scale about: pick a flat or round face, a vertex or a point".into());
                    }
                    p["about"] = scale_pick(s, x).ok_or("Pick a vertex, a face or a point to scale about")?;
                    // An edited Scale from before kept a fixed point: the pick replaces it.
                    if d.extra.contains_key("origin") {
                        p["origin"] = Value::Null;
                    }
                }
                None if d.extra.contains_key("origin") || d.extra.contains_key("about") => {}
                None => p["about"] = json!("centre"),
            }
            ("solid.scale", p)
        }
        Kind::OffsetFaces { .. } => {
            need(0, "faces")?;
            // A curved face's viewport hit lies on a display triangle. Keep the selected
            // topology identity instead of asking that approximate point to pick a face again.
            let state = crate::open_meshing::session_world(s);
            let faces: Option<Vec<String>> = sels(d, 0)
                .iter()
                .map(|sel| {
                    let Sel::Face { body, index, .. } = sel else { return None };
                    let body = state.body(body)?;
                    solidcraft_engine::doc::naming::face_names(body).get(*index).filter(|name| !name.is_empty()).cloned()
                })
                .collect();
            let faces = faces.ok_or("select faces first")?;
            ("solid.offset_face", with_single_body(json!({"faces": faces}), sels(d, 0)))
        }
        Kind::TransformFace { translate, axis, custom_axis, angle, explicit_pivot, origin } => {
            let [pick @ Sel::Face { body, .. }] = sels(d, 0) else { return Err("select a face first".into()) };
            if let Some(input) = transform_face::pivot_input(d) {
                return Err(pick_first(input));
            }
            if is_mesh_body(s, body) {
                return Err(tr!("ui.transform_face.mesh_body", body = body));
            }
            let at = transform_face::pick_point(s, pick).ok_or_else(|| tr!("ui.transform_face.pick_interior").to_owned())?;
            let pivot = explicit_pivot.then_some(origin);
            let mut p = transform_face::motion(s, translate, *axis, custom_axis, angle, pivot)?;
            p["face"] = pt(at);
            p["body"] = json!(body);
            ("solid.transform_face", p)
        }
        Kind::Thread { designation, length, suggested, options, .. } => {
            need(0, "a cylindrical face")?;
            // A custom thread's row that is no length or angle makes no designation to apply.
            if let Some(error) = options.custom_error() {
                return Err(error.to_string());
            }
            let mut common = Value::Object(d.extra.clone());
            if let Some(params) = common.as_object_mut() {
                params.remove("face");
                params.remove("faces");
                params.remove("single_face_selection");
            }
            if !designation.trim().is_empty() && suggested.as_deref() != Some(designation.as_str()) {
                common["designation"] = json!(designation.trim());
            }
            crate::dialogs_thread::put_params(&mut common, length, options, &d.inputs);
            if common.get("tip").is_some() && options.tip != crate::dialogs_thread::sent_tip(options, &app.session.doc) {
                common["tip"] = json!(crate::dialogs_thread::sent_tip(options, &app.session.doc));
            }
            let mut seen = std::collections::BTreeSet::new();
            let mut faces = Vec::new();
            for pick in sels(d, 0) {
                let Sel::Face { body, index, point } = pick else { continue };
                if *index == usize::MAX {
                    return Err(solidcraft_engine::doc::DocError::reselect("face").to_string());
                }
                if seen.insert((body, index)) {
                    faces.push(json!({"body": body, "point": pt(*point)}));
                }
            }
            if faces.len() == 1 && d.inputs.first().is_some_and(|input| !input.multi) {
                common["single_face_selection"] = json!(true);
            }
            common["faces"] = json!(faces);
            return Ok(vec![("solid.thread".to_string(), common)]);
        }
        Kind::Material { index, editor } => {
            if editor.editing() {
                return Err(tr!("material.editor.save_or_discard").to_string());
            }
            need(0, "bodies")?;
            let name = s.doc.material_names().get(*index).cloned().ok_or_else(|| tr!("material.selection.choose").to_string())?;
            ("material.assign", json!({"bodies": sels(d, 0).body_names(), "material": name}))
        }
        Kind::Section { offset, flip, hatch, edit, slice, thickness, .. } => {
            if !d.extra.contains_key("plane") {
                need(0, "a plane or planar face")?;
            }
            let (cut, turned) = section_cut(s, d)?;
            // An origin plane goes by name while it is not turned: the reply then gives its axis.
            let plane = match sels(d, 0).first() {
                Some(Sel::Plane { name, .. }) if !turned && matches!(name.as_str(), "XY" | "XZ" | "YZ") => json!(name),
                _ => json!({"origin": pt(cut.origin), "normal": pt(cut.normal())}),
            };
            // Save keeps it as a saved section of the design: the one opened, else the next
            // "Section N". It joins the planes on show, or moves the one opened.
            let name = d.extra.get("saved").and_then(Value::as_str).map_or_else(|| next_section_name(s), str::to_string);
            let mut p = json!({"plane": plane, "offset": offset, "flip": flip, "hatch": hatch, "save": name});
            if *slice {
                p["slice"] = json!(thickness);
                p["flip"] = json!(false);
            }
            match edit {
                Some(id) => p["replace"] = json!(id),
                None => p["add"] = json!(true),
            }
            ("inspect.section", p)
        }
        Kind::Move { .. } => return crate::dialogs_move::commands(app, d),
        Kind::Hole { diameter, depth, kind, cb_diameter, cb_depth, cs_diameter, cs_angle, opts } => {
            let folder = crate::hole_folder::active(d);
            let position_start = d.extra.get("from_position").and_then(Value::as_bool);
            let keep_position = position_start.is_some() && !opts.multiple && matches!(sels(d, 0), [Sel::Face { body, .. }] if body.is_empty());
            if !folder {
                need(0, if opts.multiple { "sketch points" } else { "a face position" })?;
            }
            let ty = match *kind {
                0 if opts.angled => "drilled",
                k => HOLE_TYPES.get(k).copied().unwrap_or("simple"),
            };
            // One hole per picked face position, or one Hole feature per sketch for sketch points.
            let mut places: Vec<Value> = Vec::new();
            if folder {
                // Every hole of a folder keeps its own place (`hole_folder`).
                places.push(json!({}));
            } else if opts.multiple {
                let mut by_sketch: Vec<(u64, Vec<String>)> = Vec::new();
                for x in sels(d, 0) {
                    if let Sel::SketchPoint { id } = x
                        && let Some((sk, pid)) = id.split_once(':')
                        && let Ok(sk) = sk.parse::<u64>()
                    {
                        match by_sketch.iter_mut().find(|(s, _)| *s == sk) {
                            Some((_, v)) => v.push(pid.to_string()),
                            None => by_sketch.push((sk, vec![pid.to_string()])),
                        }
                    }
                }
                let all_points = d.extra.get("all_points").and_then(Value::as_bool).unwrap_or(false);
                let flip = d.extra.get("flip").and_then(Value::as_bool).unwrap_or(false);
                places.extend(
                    by_sketch
                        .into_iter()
                        .map(|(sk, ids)| if all_points { json!({ "sketch": sk }) } else { json!({"sketch": sk, "points": ids}) })
                        .map(|mut place| {
                            if flip {
                                place["flip"] = json!(true);
                            }
                            place
                        }),
                );
            } else {
                // One hole per pick: a curved surface split at its seam is picked whole (both
                // halves, the clicked one first), but the hole goes where it was clicked only. A
                // face takes one hole, or several when Preferences says so.
                let several = crate::hole_place::several(app, d).then(|| crate::hole_place::several_places(s, sels(d, 0)));
                let mut taken: Vec<Sel> = Vec::new();
                for (i, x) in sels(d, 0).iter().enumerate() {
                    let skip = match &several {
                        Some(places) => !places.contains(&i),
                        None => !matches!(x, Sel::Face { .. }) || taken.iter().any(|t| same_face(t, x)),
                    };
                    if skip {
                        continue;
                    }
                    taken.extend(crate::viewport::grouped_selection(s, x));
                    let kept = d.extra.get("position_exprs").filter(|k| face_point(x).is_some_and(|p| p == k["point"])).map(|k| k["at"].clone());
                    // A place snapped to a sketch point keeps the point, so the hole follows it (#2110).
                    let snapped = if kept.is_none() && !keep_position { single_hole_point(app, d, x) } else { None };
                    places.extend(face_point(x).map(|p| match snapped {
                        Some((sk, id)) => json!({"sketch": sk, "points": [id], "single": true}),
                        None => json!({ "position": kept.unwrap_or(p) }),
                    }));
                }
                // Reference edges (#37) place the one hole by its distances from them, from where
                // it was picked.
                let references = crate::hole_refs::params(d);
                if !references.is_empty() {
                    let at = sels(d, 0).iter().find_map(face_point);
                    match (places.as_mut_slice(), at) {
                        ([place], Some(at)) => *place = json!({"position": at, "references": references}),
                        _ => return Err("reference edges place one hole: pick one place on the face".into()),
                    }
                }
            }
            let mut out = Vec::new();
            for place in places {
                let mut params = place;
                if opts.clearance {
                    // A clearance hole: the bolt size and fit, and the diameter only when it is
                    // not the table's.
                    let (_, fit) = crate::dialogs_hole::CLEARANCE_FITS.get(opts.clearance_fit).copied().ok_or("select a clearance fit")?;
                    solidcraft_engine::cmd::clearance_diameter(&opts.clearance_size, fit).ok_or("select a bolt size from M1.6 to M64")?;
                    params["clearance"] = json!(opts.clearance_size.trim());
                    params["fit"] = json!(fit);
                    if let Some(d) = opts.clearance_diameter.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
                        params["diameter"] = json!(d);
                    }
                } else if !opts.tapped {
                    params["diameter"] = json!(diameter);
                } else if let Some(drill) = opts.drill.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
                    params["diameter"] = json!(drill);
                }
                params["type"] = json!(ty);
                if let Some(from_position) = position_start {
                    params["from_position"] = json!(from_position && keep_position);
                }
                if keep_position && let Some(direction) = d.extra.get("direction") {
                    params["direction"] = direction.clone();
                }
                if to_object_on(&d.inputs) {
                    params["to"] = object_point(&d.inputs, TO_OBJECT).ok_or("select the object to drill to")?;
                } else if !opts.all {
                    params["depth"] = json!(depth);
                }
                // The seat where the hole comes out (#17908), for a hole that comes out or already has one.
                if crate::dialogs_hole::far_side_offered(opts, to_object_on(&d.inputs)) {
                    match opts.far {
                        1 => {
                            params["far"] = json!({"type": "counterbore", "cb_diameter": opts.far_diameter.trim(), "cb_depth": opts.far_depth.trim()})
                        }
                        2 => {
                            params["far"] = json!({"type": "countersink", "cs_diameter": opts.far_diameter.trim(), "cs_angle": opts.far_angle.trim()})
                        }
                        _ => {}
                    }
                }
                if ty == "drilled" || (opts.angled && !opts.all) {
                    params["tip_angle"] = json!(opts.tip_angle);
                }
                if opts.tapped {
                    // A row of a custom size or of the Custom series that makes no designation.
                    if let Some(error) = crate::dialogs_thread::hole_thread_error(opts) {
                        return Err(error.to_string());
                    }
                    // A thread the thread service reads, of a hole's side (a text parameter or
                    // expression by the size it comes to now); the refusal is the document's.
                    crate::dialogs_thread::tapped_size(&s.doc, &opts.thread)?;
                    params["thread"] = json!(opts.thread.trim());
                    if let Some(class) = crate::dialogs_thread::hole_class_param(&s.doc, &opts.thread, opts.thread_class.as_deref()) {
                        params["thread_class"] = class;
                    }
                    if !opts.thread_full_depth {
                        params["thread_depth"] = json!(opts.thread_depth.trim());
                    }
                    if opts.hand != solidcraft_engine::doc::thread_forms::ThreadHand::Right {
                        params["hand"] = json!(opts.hand);
                    }
                    if opts.modeled {
                        params["modeled"] = json!(true);
                        if let Some(e) = opts.ease_out.param() {
                            params["ease_out"] = e;
                        }
                    }
                }
                match *kind {
                    1 => {
                        // A clearance counterbore sized to a cap screw's head sends the head,
                        // and the diameter or depth only when they are not the head's.
                        let head = if opts.clearance { crate::dialogs_hole::SCREW_HEADS.get(opts.head).and_then(|h| h.1) } else { None };
                        if let Some(standard) = head.filter(|s| crate::dialogs_hole::head_hole_kind(s) == 1) {
                            if let Some(problem) = crate::dialogs_hole::head_problem(opts) {
                                return Err(problem);
                            }
                            let (d, h) = crate::dialogs_hole::head_counterbore_texts(opts).unwrap_or_default();
                            params["head"] = json!(standard);
                            if cb_diameter.trim() != d {
                                params["cb_diameter"] = json!(cb_diameter);
                            }
                            if cb_depth.trim() != h {
                                params["cb_depth"] = json!(cb_depth);
                            }
                        } else {
                            params["cb_diameter"] = json!(cb_diameter);
                            params["cb_depth"] = json!(cb_depth);
                        }
                        let bridge = opts.bridge.trim();
                        if !bridge.is_empty() {
                            if !app.session.doc.eval(bridge, ValueKind::Length).is_ok_and(|t| t > 0.0) {
                                return Err("the bridge layer must be a positive length, such as 0.2 mm, or empty for none".into());
                            }
                            params["bridge"] = json!(bridge);
                        }
                    }
                    2 => {
                        // A clearance countersink sized to a countersunk screw's head sends the
                        // head, and the diameter or angle only when they are not the head's.
                        let head = if opts.clearance { crate::dialogs_hole::SCREW_HEADS.get(opts.head).and_then(|h| h.1) } else { None };
                        if let Some(standard) = head.filter(|s| crate::dialogs_hole::head_hole_kind(s) == 2) {
                            if let Some(problem) = crate::dialogs_hole::head_problem_for(opts, 2) {
                                return Err(problem);
                            }
                            let (d, a) = crate::dialogs_hole::head_texts(opts, 2).unwrap_or_default();
                            params["head"] = json!(standard);
                            if cs_diameter.trim() != d {
                                params["cs_diameter"] = json!(cs_diameter);
                            }
                            if cs_angle.trim() != a {
                                params["cs_angle"] = json!(cs_angle);
                            }
                        } else {
                            params["cs_diameter"] = json!(cs_diameter);
                            params["cs_angle"] = json!(cs_angle);
                        }
                        let head_clearance = opts.head_clearance.trim();
                        if !head_clearance.is_empty() {
                            if !app.session.doc.eval(head_clearance, ValueKind::Length).is_ok_and(|t| t.is_finite() && t >= 0.0) {
                                return Err("the countersink head clearance must be a non-negative length, such as 1 mm, or empty for none".into());
                            }
                            params["head_clearance"] = json!(head_clearance);
                        }
                    }
                    _ => {}
                }
                if let Some(targets_input) = d.inputs.iter().find(|i| i.label == targets::TARGETS) {
                    if !targets_input.items.is_empty() {
                        params["targets"] = json!(targets_input.items.body_names());
                    } else if d.editing.is_some() {
                        if let Some(wildcard) = d.extra.get("participants") {
                            params["participants"] = wildcard.clone();
                        } else {
                            params["targets"] = json!([]);
                        }
                    }
                }
                out.push(("solid.hole".to_string(), params));
            }
            return Ok(out);
        }
        Kind::Primitive { cmd, fields, operation, at, .. } => {
            let mut p = serde_json::Map::new();
            for (k, v) in fields {
                p.insert((*k).into(), json!(v));
            }
            if *cmd == "solid.coil" {
                let (sketch, selected_profiles) = profiles();
                // Like Revolve's qualified pick, keep the original owner when the profile
                // changes. The saved axis and base remain in effect until the axis is replaced.
                if let Some((id, _)) = d.editing
                    && let Some(FeatureKind::Coil { sketch: Some(original), axis_ref: Some(AxisRef::SketchLine { curve, sketch: None }), .. }) =
                        s.doc.feature(id).map(|f| &f.kind)
                    && sketch.as_u64() != Some(original.0)
                    && d.extra.get("axis") == Some(&json!({"curve": curve}))
                {
                    p.insert("axis".into(), json!({"sketch": original.0, "curve": curve}));
                }
                if !sketch.is_null() {
                    p.insert("sketch".into(), sketch);
                    p.insert("profiles".into(), selected_profiles);
                    p.remove("diameter");
                    p.remove("section_size");
                }
            }
            if *cmd == "solid.coil" {
                // Sized by height: the command gets the height and the one other of the pair (#20674).
                let by = d.extra.get("size_by").and_then(Value::as_str);
                match by {
                    Some("height_pitch") => {
                        p.remove("revolutions");
                    }
                    Some("height_revolutions") => {
                        p.remove("pitch");
                    }
                    _ => {}
                }
                if by.is_some()
                    && let Some(height) = d.extra.get("coil_height").and_then(Value::as_str)
                {
                    p.insert("height".into(), json!(height));
                    // The height end to end (#20736); a sketch's section has only its centre line.
                    if d.extra.get("height_measure").and_then(Value::as_str) == Some("overall") && !p.contains_key("sketch") {
                        p.insert("height_measure".into(), json!("overall"));
                    }
                }
            }
            if let Some((point, normal)) = *at {
                match *cmd {
                    "solid.box" | "solid.wedge" => {
                        p.insert("corner".into(), box_corner(s, fields, point, normal));
                    }
                    "solid.cylinder" | "solid.coil" | "solid.cone" => {
                        p.insert("base".into(), pt(point));
                        if let Some(n) = normal.filter(|_| *cmd != "solid.coil" || !d.extra.contains_key("axis")) {
                            // An axis of expressions (#18822) that still points along the face's
                            // normal is kept as written, so it goes on following its parameters.
                            let written = d
                                .extra
                                .get("axis")
                                .filter(|a| a.as_array().is_some_and(|c| c.iter().any(Value::is_string)))
                                .filter(|a| axis_now(s, a).is_some_and(|now| now.dot(n) > 1.0 - 1e-9));
                            p.insert("axis".into(), written.cloned().unwrap_or_else(|| pt(n)));
                        }
                        // Reference edges (#6380) place the base by its distances from them.
                        let references = crate::hole_refs::params(d);
                        if !references.is_empty() {
                            p.insert("references".into(), json!(references));
                        }
                    }
                    _ => {
                        p.insert("center".into(), pt(point));
                    }
                }
            } else {
                crate::primitive_placement::params(s, cmd, &d.extra, &mut p);
                // A cylinder edited away from its face (an axis of expressions that isn't square
                // to it now, #18822) keeps its reference edges, never none.
                if crate::hole_refs::stands(cmd)
                    && let Some((id, _)) = d.editing
                    && let Some(references) = cylinder_references_now(s, id)
                {
                    p.insert("references".into(), json!(references));
                }
            }
            if *cmd == "solid.coil" {
                crate::primitive_placement::plane_params(s, sels(d, 0).first(), d.extra.get("axis"), &mut p)?;
            }
            // A refilled reference already carries its saved axis and base. A new pick
            // clears the saved axis and supplies its own origin.
            if *cmd == "solid.coil"
                && !d.extra.contains_key("axis")
                && let Some(sel) = sels(d, 1).first()
            {
                let profile_sketch = sels(d, 0).profiles().first().map(|(sketch, _)| *sketch);
                let mut axis = coil_axis_param(app, sel, profile_sketch)?;
                if axis.get("type").and_then(Value::as_str) == Some("placed_edge")
                    && d.editing.and_then(|(id, _)| s.doc.feature(id)).is_none_or(|f| f.component == s.active_component)
                    && let Some(path) = &s.active_occurrence_path
                {
                    axis["author_path"] = json!(path);
                }
                p.insert("axis".into(), axis);
                if let Some((origin, _)) = axis_of(app, sel) {
                    p.insert("base".into(), pt(origin));
                }
            }
            p.insert("operation".into(), json!(OPS.get(*operation).copied().unwrap_or("new")));
            (cmd, Value::Object(p))
        }
        Kind::BoundaryFill { operation, cells, .. } => {
            need(0, "the tool bodies")?;
            let picked: Vec<Value> = cells.iter().filter(|c| c.2).map(|c| pt(c.0)).collect();
            if picked.is_empty() {
                return Err("tick the cells to fill".into());
            }
            let mut p = json!({"planes": fill_plane_names(sels(d, 0)), "cells": picked, "operation": OPS.get(*operation).copied().unwrap_or("new")});
            put_bodies_and_features(&mut p, sels(d, 0), "tools", "tool_features", None);
            ("solid.boundary_fill", p)
        }
        Kind::Combine { operation, keep_tools, offset, round_edges, picked_faces, radius, placement } => {
            need(0, "the target body")?;
            need(1, "tool bodies")?;
            let target = sels(d, 0).body_names().into_iter().next().unwrap_or_default();
            let op = OPS.get(*operation).copied().unwrap_or("join");
            let mut p = json!({"target": target, "operation": op, "keep_tools": keep_tools});
            put_bodies_and_features(&mut p, sels(d, 1), "tools", "tool_features", Some(&target));
            // Only a cut takes an offset. A literal zero is the same as none; an expression that
            // is zero now (a parameter) is kept, so the cut follows it when it changes.
            let offset = offset.trim();
            if op == "cut" && !offset.is_empty() && !literal_zero(offset) {
                p["offset"] = json!(offset);
                if *round_edges {
                    p["offset_edges"] = json!("round");
                    if !radius.trim().is_empty() {
                        p["offset_radius"] = json!(radius.trim());
                    }
                }
                if *picked_faces {
                    let faces = d.inputs.iter().find(|i| i.label == COMBINE_OFFSET_FACES).map(|i| i.items.face_points()).unwrap_or_default();
                    if faces.is_empty() {
                        return Err("select the tool faces to offset".into());
                    }
                    p["offset_faces"] = json!(faces.iter().map(|f| [f.x, f.y, f.z]).collect::<Vec<_>>());
                }
            }
            // The one tool placed against the target (#23542).
            let tool_count =
                p.get("tools").and_then(Value::as_array).map_or(0, Vec::len) + p.get("tool_features").and_then(Value::as_array).map_or(0, Vec::len);
            if let Some(rules) = crate::dialogs_combine::placement(app, placement, &d.inputs, tool_count) {
                p["placement"] = rules?;
            }
            ("solid.combine", p)
        }
        Kind::FingerJoint { count, clearance, inverted, edge_offset } => {
            let bodies = sels(d, 0).body_names();
            if bodies.len() < 2 || bodies.len() > solidcraft_engine::doc::MAX_FINGER_JOINT_BODIES {
                return Err(tr!("ui.finger_joint_select_bodies").into());
            }
            let mut seen = std::collections::BTreeSet::new();
            if bodies.iter().any(|name| !seen.insert(name)) {
                return Err(tr!("ui.finger_joint_select_different").into());
            }
            let count = count
                .trim()
                .parse::<usize>()
                .ok()
                .filter(|n| (1..=64).contains(n))
                .ok_or_else(|| tr!("ui.finger_joint_invalid_count").to_string())?;
            if clearance.trim().is_empty() {
                return Err(tr!("ui.finger_joint_enter_clearance").into());
            }
            let edge_offset = if edge_offset.trim().is_empty() { Value::Null } else { json!(edge_offset) };
            (
                "solid.finger_joint",
                json!({"bodies": bodies, "count": count, "clearance": clearance, "inverted": inverted, "edge_offset": edge_offset}),
            )
        }
        Kind::EditParam { name, expr } => ("parameters.change", json!({"name": name, "expression": expr})),
        Kind::Rename { feature, name } => ("timeline.rename", json!({"feature": feature, "name": name})),
        Kind::RenameGroup { group, name } => ("timeline.rename_group", json!({"group": group, "name": name})),
        Kind::ConfirmDelete { features, groups, .. } => ("timeline.delete", crate::timeline::delete_params(features, groups)),
        Kind::SketchIntersect { projection_link, construction, .. } => {
            need(0, "geometry or bodies")?;
            let refs = sels(d, 0)
                .iter()
                .map(|sel| match sel {
                    Sel::Body { name } => Ok(json!({"body": name})),
                    Sel::Face { body, point, .. } => Ok(json!({"face": [point.x, point.y, point.z], "body": body})),
                    Sel::Edge { body, point, .. } => Ok(json!({"edge": [point.x, point.y, point.z], "body": body})),
                    Sel::ExternalSketchCurve { sketch, id } => Ok(json!({"sketch": sketch, "curve": id})),
                    _ => Err("select geometry or bodies".to_string()),
                })
                .collect::<Result<Vec<_>, _>>()?;
            ("sketch.intersect", json!({"refs": refs, "projection_link": projection_link, "construction": construction}))
        }
        Kind::SketchProject { projection_link, construction, .. } => {
            need(0, "geometry or bodies")?;
            let refs =
                crate::tools::projection_preselection(sels(d, 0)).ok_or_else(|| "select geometry or bodies that can be projected".to_string())?;
            ("sketch.project", json!({"refs": refs, "projection_link": projection_link, "construction": construction}))
        }
        Kind::Sketch | Kind::Measure { .. } => return Ok(Vec::new()),
        Kind::Assembly(k) => return crate::dialogs_assembly::commands(app, k, &d.inputs),
        Kind::Sheet(k) => return crate::dialogs_sheet::commands(app, k, &d.inputs, &d.extra),
        Kind::Surface(k) => return crate::dialogs_surface::commands(app, k, &d.inputs, &d.extra),
        Kind::SketchModify(k) => return crate::sketch_modify_ui::commands(app, k, &d.inputs, &d.extra),
        Kind::SaveMesh(k) => return crate::dialogs_save_mesh::commands(k, &d.inputs),
        Kind::UrdfExport(_)
        | Kind::SdfExport(_)
        | Kind::StepExport { .. }
        | Kind::Package(_)
        | Kind::ViewDxf { .. }
        | Kind::ViewNavigator(_)
        | Kind::InsertDesign(_) => {
            return Ok(Vec::new());
        }
        Kind::InsertDrawing(p) => return crate::dialogs_insert_drawing::commands(p),
        Kind::InsertAirfoil(a) => return crate::dialogs_insert_airfoil::commands(a),
        Kind::Gear(g) => return crate::dialogs_gear::commands(g),
        Kind::ShaftSpline(k) => return crate::dialogs_shaft_spline::commands_with(app, k, &d.inputs),
        Kind::Plastic(k) => return crate::dialogs_plastic::commands(app, k, &d.inputs, &d.extra),
        Kind::Frame(k) => return crate::dialogs_frame::commands(app, k, &d.inputs, &d.extra),
        Kind::EndCap(k) => return crate::dialogs_end_cap::commands(app, k, &d.inputs, &d.extra),
        Kind::EndPlate(k) => return crate::dialogs_end_plate::commands(app, k, &d.inputs, &d.extra),
        // with the picks in the view and the weld it replaces: OK places what the preview shows
        Kind::Weld(_) => return crate::dialogs_weld::request(d).map(|p| vec![("weld.create".into(), p)]),
        Kind::Dogbone(k) => return crate::dialogs_dogbone::commands(app, k, &d.inputs, &d.extra),
        Kind::TabSlot(k) => return crate::dialogs_tab_slot::commands(app, k, &d.inputs, &d.extra),
        Kind::CellGrid(k) => return crate::dialogs_cell_grid::commands(app, k, &d.inputs, &d.extra),
        Kind::LivingHinge(k) => return crate::dialogs_living_hinge::commands(app, k, &d.inputs, &d.extra),
        Kind::RotateMember(k) => return crate::dialogs_rotate_member::commands(app, k, &d.inputs, &d.extra, d.editing.is_some()),
        Kind::FrameTrim(k) => return crate::dialogs_frame::trim_commands(app, k, &d.inputs, &d.extra),
        Kind::Gusset(k) => return crate::dialogs_gusset::commands(app, k, &d.inputs, &d.extra),
        Kind::FramePlate(k) => return crate::dialogs_frame_plate::commands(app, k, &d.inputs, &d.extra),
        Kind::CapturePosition(k) => return crate::dialogs_capture::commands(app, k),
        Kind::Appearance(k) => return Ok(crate::dialogs_appearance::commands(k, &d.inputs)),
        Kind::Motion(k) => return crate::dialogs_motion::commands(app, k, &d.inputs),
        Kind::Part(k) => return crate::dialogs_parts::commands(app, k, &d.inputs),
        Kind::PartSize(k) => return crate::dialogs_part_size::commands(app, k),
        Kind::Pulley(k) => return crate::dialogs_pulley::commands(app, k),
        Kind::Tspline(k) => return crate::dialogs_tspline::commands(app, k, &d.inputs),
        // Its changes ran as they were made.
        Kind::TsplineEdit(_) => return Ok(Vec::new()),
        Kind::Generator(k) => return crate::dialogs_generator::commands(app, k),
        Kind::Text(k) => return crate::sketch_text::commands(app, k),
        Kind::TextMove(k) => return crate::sketch_text_move::commands(app, k),
        Kind::Note(k) => return crate::model_notes::commands(app, k, &d.inputs),
        Kind::ModelGdt(k) => return crate::model_gdt::commands(app, k, &d.inputs),
    };
    let mut params = params;
    d.kind.fill_simple_params(&mut params);
    if let Value::Object(m) = &mut params {
        if d.pattern_skip_command().is_some() && !d.skipped_pattern_slots.is_empty() {
            m.insert("skip".into(), json!(d.skipped_pattern_slots));
        }
        if d.pattern_skip_command().is_some() && !d.skipped_pattern_members.is_empty() {
            m.insert("skip_members".into(), json!(d.skipped_pattern_members));
        }
        // A fillet option that doesn't apply with the others is never sent.
        let fillet = matches!(d.kind, Kind::Fillet { chamfer: false, .. });
        let coil_profile = cmd == "solid.coil" && m.contains_key("sketch");
        for (k, v) in &d.extra {
            if cmd == "solid.pattern.rectangular" && !pattern_extra_applies(d, k) {
                continue;
            }
            // The coil's size choice and height are put in the parameters by the command's own rows.
            if k == "size_by" || k == "coil_height" || k == "height_measure" {
                continue;
            }
            // Edit state of a Revolve's face To Object, sent as `to` above.
            if k == REVOLVE_TO_FACE || k == SOLID_SWEEP_SAVED_AXIS {
                continue;
            }
            // The Component name goes with New Component only (`dialogs_new_component::apply`).
            if k == crate::dialogs_new_component::NAME {
                continue;
            }
            // "Use fixed plane" goes on the face pick (`base`, above).
            if takes_fixed_face(&d.kind) && (k == FIXED_FACE || k == FIXED_OFFER) {
                continue;
            }
            // Join goes with bodies, the copy's kind and whether it follows with components.
            if matches!(d.kind, Kind::Mirror)
                && (if d.pattern_uses_components() { k == "combine" || k == "name" || k == "feature_edit_name" } else { k == "as" || k == "follow" })
            {
                continue;
            }
            // A body pattern redefined into one of components leaves its body copies' options behind.
            // Nor do picked faces make body copies.
            if matches!(k.as_str(), "join" | "body_name_template" | "body_name_start")
                && (d.pattern_uses_faces() || (d.pattern_uses_components() && d.editing.is_some()))
            {
                continue;
            }
            // Saved selection mode is editor state, not a command parameter.
            if matches!(d.kind, Kind::Split { .. }) && k == "split_tool_mode"
                || m.contains_key("trim_planes") && matches!(k.as_str(), "tool_sketch" | "tool_curves")
            {
                continue;
            }
            // So is an older Offset Plane's kept origin: it goes as `centred` (above).
            if matches!(d.kind, Kind::OffsetPlane { .. }) && k == "keep_origin" {
                continue;
            }
            if fillet && !dense::fillet_option_applies(&d.extra, k) {
                continue;
            }
            // A chamfer's Corners choice is sent as `corner` with its edges, for an equal chamfer
            // only (`dense::chamfer_corner_param`).
            if matches!(d.kind, Kind::Fillet { chamfer: true, .. }) && k == "corner" {
                continue;
            }
            if matches!(d.kind, Kind::Fillet { .. }) && k == KEPT_EDGE_RADII {
                continue;
            }
            if k == KEPT_MARGINS {
                if v.get("margin") == m.get("margin")
                    && let Some(sides) = v.get("margins")
                {
                    m.insert("margins".into(), sides.clone());
                }
                continue;
            }
            // Keep the primitive section in the dialog while a sketch supplies the profile. The
            // dialog has no end cut control to clear one an edited coil kept.
            if coil_profile && matches!(k.as_str(), "diameter" | "section_size" | "section" | "section_position" | "start_angle" | "end_cut") {
                continue;
            }
            m.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    // Picks on two or more bodies: one command per body, with that body's edges and its name (#12453).
    if matches!(d.kind, Kind::Fillet { .. }) {
        let groups = edges_by_body(s, sels(d, 0));
        if groups.len() > 1 {
            if d.editing.is_some() {
                return Err("pick edges on one body to edit this feature".into());
            }
            let fillet = matches!(d.kind, Kind::Fillet { chamfer: false, .. });
            let variable = matches!(d.extra.get("type").and_then(Value::as_str), Some("variable" | "spline"));
            if fillet && (variable || params.get("setbacks").is_some()) {
                return Err("a variable or spline fillet, or corner setbacks, take edges on one body".into());
            }
            return groups
                .into_iter()
                .enumerate()
                .map(|(i, (body, pts))| {
                    let mut p = params.clone();
                    // One name is for one feature: of several made at once, the first takes it.
                    if i > 0
                        && let Some(map) = p.as_object_mut()
                    {
                        map.remove("name");
                    }
                    p["edges"] = Value::Array(pts.into_iter().map(pt).collect());
                    p["body"] = json!(body);
                    if fillet {
                        fillet_face_params(s, &mut p, sels(d, 0), Some(&body))?;
                    }
                    Ok((cmd.to_string(), p))
                })
                .collect();
        }
    }
    Ok(vec![(cmd.to_string(), params)])
}

/// The corner of a box placed at `p`: standing on a face whose normal is along an axis (centred
/// on `p` across the face), otherwise centred on `p`. Sizes that are expressions stay
/// expressions, so the box keeps standing on the face when they change.
fn box_corner(s: &Session, fields: &[(&'static str, String)], p: Vec3, normal: Option<Vec3>) -> Value {
    let size =
        |k: &str| fields.iter().find(|f| f.0 == k).map(|f| crate::length_input::expression(&s.doc, &f.1, ValueKind::Length)).unwrap_or_default();
    let along = |axis: Vec3| normal.map(|n| n.dot(axis)).filter(|d| d.abs() > 1.0 - 1e-9);
    let coord = |c: f64, size: String, axis: Vec3| {
        // How much of the size lies behind `p`: none (or all) along the face normal, half across it.
        let back = match along(axis) {
            Some(d) if d > 0.0 => return json!(c),
            Some(_) => 1.0,
            None => 0.5,
        };
        // A plain length ("20 mm", "2 in"; a bare number has the design's unit by now) gives a
        // plain number (mm).
        // A size typed as `l = 20` is placed by its value: `l` exists only once the box does.
        let size = solidcraft_engine::doc::expr::definition(&size).map_or(size.clone(), |(_, rhs)| rhs.to_string());
        let plain = solidcraft_engine::doc::expr::is_literal(&size)
            .then(|| solidcraft_engine::doc::Document::eval_in(&Default::default(), &size, ValueKind::Length).ok())
            .flatten();
        match plain.filter(|v| v.is_finite()) {
            Some(v) => json!(c - back * v),
            None if back < 1.0 => json!(format!("{c} mm - ({size}) / 2")),
            None => json!(format!("{c} mm - ({size})")),
        }
    };
    json!([coord(p.x, size("length"), Vec3::X), coord(p.y, size("width"), Vec3::Y), coord(p.z, size("height"), Vec3::Z)])
}

/// Switch an extrude's first input between profiles and faces, and (thin) profiles and curves;
/// picks the other kind doesn't take are dropped.
fn set_thin(inputs: &mut [SelInput], thin: bool) {
    if let Some(input) = inputs.first_mut() {
        input.accept = if thin { THIN_ACCEPT } else { EXTRUDE_ACCEPT };
        input.label = if thin { "Profiles/Curves" } else { "Profiles" };
        input.items.retain(|x| match x {
            Sel::Profile { .. } => true,
            Sel::SketchCurve { .. } => thin,
            Sel::Face { .. } => !thin,
            _ => false,
        });
    }
}

/// The features that made these bodies (what patterns and mirrors copy).
/// The features a pattern repeats: picked features as they are, picked bodies by the features
/// that made them.
/// Whether the pattern being edited is already one of components.
fn edits_components(d: &Dialog, s: &Session) -> bool {
    d.editing.is_some_and(|(id, _)| s.doc.is_component_pattern(id))
}

/// What a pattern or mirror copies: picked features are replayed; picked bodies are copied as
/// they are now, with every feature that shaped them (a fillet after the extrude included).
///
/// Placements picked for a new pattern that are each the first, root-level placement of their
/// component make a pattern of components: a timeline feature that follows its count and spacing
/// and can be previewed and edited (#22942). Any other picked placements are sent as they are
/// (`occurrences`): the engine makes a pattern of root-level placements of different components
/// that copies each from the one picked, and places any others once (a pattern being redefined
/// into them is then refused). An edited pattern of components always sends its components (#21044).
pub(crate) fn pattern_objects(s: &Session, objects: &[Sel], editing: bool, p: &mut Value) {
    let placements = objects.iter().any(|x| matches!(x, Sel::Occurrence { .. }));
    let faces: Vec<(&str, Vec3)> =
        objects.iter().filter_map(|x| if let Sel::Face { body, point, .. } = x { Some((body.as_str(), *point)) } else { None }).collect();
    if let Some((body, _)) = faces.first() {
        p["faces"] = faces.iter().map(|(_, point)| pt(*point)).collect();
        // Faces of two bodies name neither: the command then says so.
        if faces.iter().all(|(other, _)| other == body) && s.model.state().body(body).is_some() {
            p["body"] = json!(body);
        }
    } else if placements && !editing && !placements_are_first_of_their_components(s, objects) {
        let paths: Vec<&Vec<u64>> = objects.iter().filter_map(|x| if let Sel::Occurrence { path } = x { Some(path) } else { None }).collect();
        p["occurrences"] = json!(paths);
    } else if objects.iter().any(|x| matches!(x, Sel::Feature { .. })) {
        p["features"] = json!(pattern_features(s, objects));
    } else if placements {
        let mut names = Vec::new();
        for x in objects {
            let Sel::Occurrence { path } = x else { continue };
            let Ok(place) = s.occurrence_placement(path) else { continue };
            let Some(name) = s.doc.components.iter().find(|c| c.id == place.component).map(|c| c.name.clone()) else { continue };
            // A name two components share is refused by the engine: send the id instead.
            let name = if s.doc.find_component(&name) == Some(place.component) { name } else { place.component.to_string() };
            if !names.contains(&name) {
                names.push(name);
            }
        }
        p["components"] = json!(names);
    } else {
        p["bodies"] = json!(objects.body_names());
    }
}

/// Whether every picked object is the first placement of its component, at the root, with no two
/// picks of one component: then a pattern of those components places the same copies.
fn placements_are_first_of_their_components(s: &Session, objects: &[Sel]) -> bool {
    let mut seen: Vec<u64> = Vec::new();
    for x in objects {
        let Sel::Occurrence { path } = x else { return false };
        let [id] = path.as_slice() else { return false };
        let Some(o) = s.doc.occurrences.iter().find(|o| o.id == *id) else { return false };
        let first = s.doc.occurrences.iter().find(|q| q.component == o.component).map(|q| q.id);
        if o.parent != 0 || first != Some(*id) || seen.contains(&o.component) {
            return false;
        }
        seen.push(o.component);
    }
    !seen.is_empty()
}

fn pattern_reference_params(app: &SolveApp, d: &Dialog, p: &mut Value, direction: usize, count: &str) -> Result<bool, String> {
    let Some(index) = d.pattern_reference_input(direction) else { return Ok(false) };
    let key = PATTERN_REFERENCES[direction];
    p[key] = match (d.extra.get(key), sels(d, index).first()) {
        (Some(saved), _) => saved.clone(),
        (None, Some(pick)) => construct_ref(app, pick)?,
        (None, None) => return Err(tr(PATTERN_REFERENCE_TIP).into()),
    };
    let key = PATTERN_OFFSETS[direction];
    p[key] = d.extra.get(key).cloned().unwrap_or_else(|| json!("0 mm"));
    p[if direction == 0 { "count1" } else { "count2" }] = json!(count);
    Ok(true)
}

fn pattern_extra_applies(d: &Dialog, key: &str) -> bool {
    if PATTERN_REFERENCES.contains(&key) || PATTERN_OFFSETS.contains(&key) {
        return false; // These are resolved by pattern_reference_params.
    }
    match key {
        "distance1" | "copy_at_end1" | "alignment" | "reversed" => d.pattern_reference_input(0).is_none(),
        "distance2" | "copy_at_end2" | "alignment2" | "reversed2" => d.pattern_reference_input(1).is_none(),
        _ => true,
    }
}

fn pattern_features(s: &Session, objects: &[Sel]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let bodies: Vec<String> = objects.body_names();
    for x in objects {
        if let Sel::Feature { id } = x
            && let Some(f) = s.doc.feature(*id)
            && !out.contains(&f.name)
        {
            out.push(f.name.clone());
        }
    }
    for f in source_features(s, &bodies) {
        if !out.contains(&f) {
            out.push(f);
        }
    }
    out
}

fn source_features(s: &Session, bodies: &[String]) -> Vec<String> {
    let st = crate::open_meshing::session_world(s);
    let mut features: Vec<String> = Vec::new();
    for n in bodies {
        if let Some(f) = st.body(n).and_then(|b| s.doc.feature(b.feature)).map(|f| f.name.clone())
            && !features.contains(&f)
        {
            features.push(f);
        }
    }
    features
}

/// The sketch holding all these curve ids (the active sketch first, never `not`).
/// The sketch the curve picks `sels` are in: the one they name (a curve of the sketch being edited
/// names none), else the one [`curves_sketch`] finds for their ids. Curve ids repeat from one sketch
/// to the next, so a named sketch wins (#3726); picks in different sketches, or only in `not`, have
/// none.
pub(crate) fn picks_sketch(app: &SolveApp, sels: &[Sel], not: Option<u64>) -> Option<u64> {
    picks_sketch_in(&app.session, sels, not)
}

/// [`picks_sketch`] for a caller that has the session and not the app.
pub(crate) fn picks_sketch_in(s: &Session, sels: &[Sel], not: Option<u64>) -> Option<u64> {
    let named: Vec<Option<u64>> = sels.iter().filter_map(|x| if let Sel::SketchCurve { sketch, .. } = x { Some(*sketch) } else { None }).collect();
    if named.iter().all(Option::is_none) {
        return curves_sketch_in(s, &sels.curve_ids(), not);
    }
    // A curve of the sketch being edited names none: it is in the active sketch.
    let active = s.active_sketch;
    let first = named.iter().find_map(|k| k.or(active))?;
    named.iter().all(|k| k.or(active) == Some(first)).then_some(first).filter(|k| Some(*k) != not)
}

pub(crate) fn curves_sketch(app: &SolveApp, ids: &[String], not: Option<u64>) -> Option<u64> {
    curves_sketch_in(&app.session, ids, not)
}

pub(crate) fn curves_sketch_in(s: &Session, ids: &[String], not: Option<u64>) -> Option<u64> {
    let st = crate::open_meshing::session_world(s);
    let has =
        |sid: u64| st.sketch(sid).is_some_and(|ss| ids.iter().all(|id| ss.sketch.curve_index(id).is_some() || ss.sketch.wire_index(id).is_some()));
    if let Some(a) = s.active_sketch
        && Some(a) != not
        && has(a)
    {
        return Some(a);
    }
    st.sketches.iter().rev().map(|ss| ss.feature).find(|sid| Some(*sid) != not && has(*sid))
}

/// Whether the sketch `sketch` still holds the curve `id` (a 3D wire counts): a curve deleted
/// or renamed in that sketch leaves a pick of it naming nothing the app can use (#17550).
fn sketch_holds_curve(st: &solidcraft_engine::doc::ModelState, sketch: u64, id: &str) -> bool {
    st.sketch(sketch).is_some_and(|ss| ss.sketch.curve_index(id).is_some() || ss.sketch.wire_index(id).is_some())
}

/// An axis pick as a dialog's command takes it: [`axis_of`], and also a component's origin axis
/// picked by its Browser row while that component's Origin folder is off. The folder's eye keeps
/// its axes out of the view and its pick lists, but the row stays a way in, as it is for a sketch
/// on a hidden component origin plane (#29270).
pub(crate) fn picked_axis(app: &SolveApp, sel: &Sel) -> Option<(Vec3, Vec3)> {
    axis_of(app, sel).or_else(|| match sel {
        Sel::Axis { name, feature: None } if app.session.doc.find_feature(name).is_none() => app.session.origin_axis(name),
        _ => None,
    })
}

/// An axis selection as a line: a point on it and its unit direction (origin axes, or a straight
/// sketch line).
pub fn axis_of(app: &SolveApp, sel: &Sel) -> Option<(Vec3, Vec3)> {
    match sel {
        // The construction axis picked, by its feature id: another can share its name (#28984).
        Sel::Axis { feature: Some(id), .. } => {
            solidcraft_engine::view::construction_axes(&app.session).into_iter().find(|(f, ..)| f == id).map(|(_, _, o, d)| (o, d))
        }
        Sel::Axis { name, .. } => match name.as_str() {
            "X" => Some((Vec3::ZERO, Vec3::X)),
            "Y" => Some((Vec3::ZERO, Vec3::Y)),
            "Z" => Some((Vec3::ZERO, Vec3::Z)),
            // A construction axis by name first, so a name that looks like an origin item key
            // still reaches it; then a component origin axis by its key, when no feature
            // carries the name (the case-insensitive `find_feature` lookup, as everywhere the
            // order is pinned) and its Origin folder is shown (a disabled folder's axis is
            // neither drawn nor offered; one picked by its Browser row reaches a dialog's command
            // through `picked_axis`).
            n => solidcraft_engine::view::construction_axes(&app.session)
                .into_iter()
                .find(|(_, an, _, _)| an == n)
                .map(|(_, _, o, d)| (o, d))
                .or_else(|| {
                    if app.session.doc.find_feature(n).is_none() && app.session.construction_visible(n) { app.session.origin_axis(n) } else { None }
                }),
        },
        Sel::SketchCurve { id, .. } => {
            let st = crate::open_meshing::session_world(&app.session);
            let sid = picks_sketch(app, std::slice::from_ref(sel), None)?;
            let ss = st.sketch(sid)?;
            let (pa, pb) = if let Some(i) = ss.sketch.curve_index(id) {
                let c = ss.sketch.curves.get(i)?;
                let solidcraft_engine::sketch::CurveKind::Line { a, b } = c.kind else { return None };
                (ss.plane.to_world(ss.sketch.point(a)?), ss.plane.to_world(ss.sketch.point(b)?))
            } else {
                let w = ss.sketch.wires.get(ss.sketch.wire_index(id)?)?;
                if w.fit.len() != 2 {
                    return None;
                }
                (*w.pts.first()?, *w.pts.last()?)
            };
            Some((pa, (pb - pa).normalized()?))
        }
        // A straight model edge, along it; a circular one, about its axis.
        Sel::Edge { body, index, .. } => {
            let b = crate::open_meshing::session_world(&app.session).body(body).cloned()?;
            let m = b.mesh();
            let e = m.edges.get(*index)?;
            let (a, z) = (*e.first()?, *e.last()?);
            let Some(dir) = (z - a).normalized() else { return round_axis(&app.session, sel) };
            let tol = 1e-6 * a.dist(z).max(1.0);
            if !e.iter().all(|p| (*p - a).cross(dir).len() < tol) {
                return round_axis(&app.session, sel);
            }
            // An edge along an origin axis points the way the axis does (as picking the axis).
            let axis = [Vec3::X, Vec3::Y, Vec3::Z].into_iter().find(|x| dir.dot(*x).abs() > 1.0 - 1e-9);
            Some((a, axis.unwrap_or(dir)))
        }
        // A cylinder, cone or torus face: its axis.
        Sel::Face { .. } => round_axis(&app.session, sel),
        _ => None,
    }
}

/// The circle a picked edge lies on, from its exact curve, when the drawn edge lies on it:
/// (centre, unit normal, radius). A round edge stands for its circle wherever a 3D pick wants
/// an axis (through the centre, along the normal) or a point (the centre).
pub(crate) fn edge_circle(s: &Session, body: &str, index: usize) -> Option<(Vec3, Vec3, f64)> {
    edge_circle_in(&crate::open_meshing::session_world(s), body, index)
}

/// [`edge_circle`] in a given model state (a dialog editing a feature looks at the model before it).
pub(crate) fn edge_circle_in(st: &solidcraft_engine::doc::ModelState, body: &str, index: usize) -> Option<(Vec3, Vec3, f64)> {
    let b = st.body(body)?;
    let c = solidcraft_engine::kernel::edge_circle(&b.body, index)?;
    let tol = (b.body.size() * 1e-6).max(1e-9) * 10.0;
    let on = |p: &Vec3| (p.dist(c.center) - c.radius).abs() <= tol && (*p - c.center).dot(*c.axis).abs() <= tol;
    b.mesh().edges.get(index)?.iter().all(on).then_some((c.center, *c.axis, c.radius))
}

/// The axis of a circular edge (through its centre, along its normal) or of a cylinder, cone or
/// torus face, pointing the way the command will find it (`construct::canonical_dir`). `None`
/// for any other pick: those have no axis of their own.
pub(crate) fn round_axis(s: &Session, sel: &Sel) -> Option<(Vec3, Vec3)> {
    use solidcraft_engine::kernel::{self, FaceSurface};
    let (o, d) = match sel {
        Sel::Edge { body, index, .. } => edge_circle(s, body, *index).map(|(c, n, _)| (c, n))?,
        Sel::Face { body, index, .. } => {
            let st = crate::open_meshing::session_world(s);
            let b = st.body(body)?;
            match kernel::guard("axis of a face", || Ok(kernel::face_surface(&b.body, *index))).ok().flatten()? {
                FaceSurface::Cylinder { origin, axis, .. } => (origin, *axis),
                FaceSurface::Cone { apex, axis, .. } => (apex, *axis),
                FaceSurface::Torus { center, axis, .. } => (center, *axis),
                _ => return None,
            }
        }
        _ => return None,
    };
    o.is_finite().then(|| (o, solidcraft_engine::doc::construct::canonical_dir(d)))
}

/// An axis pick that the command keeps as a reference to the model (`{edge: [x,y,z]}`, or a face
/// as `{type: face, at, name}`), so the feature follows the edge or face: a circular edge, or a
/// cylinder, cone or torus face. Straight edges stay a fixed line, as they always have.
fn round_axis_ref(app: &SolveApp, sel: &Sel) -> Option<Value> {
    round_axis(&app.session, sel)?;
    match sel {
        Sel::Edge { .. } if !is_straight_edge(&app.session, sel) => construct_ref(app, sel).ok(),
        Sel::Face { body, index, point } => Some(clicked_face_ref(app, body, *index, *point)),
        _ => None,
    }
}

/// A clicked face as a reference by its name as well as its point. Where two faces touch at the
/// point (two cylinders along their common line), the point alone names the first body's face
/// there, and the axis is then the other face's (#20586). A face without a name keeps its point.
fn clicked_face_ref(app: &SolveApp, body: &str, index: usize, point: Vec3) -> Value {
    let state = crate::open_meshing::session_world(&app.session);
    let name = state
        .body(body)
        .filter(|b| !b.body.is_mesh())
        .and_then(|b| solidcraft_engine::doc::naming::face_names(b).get(index).cloned())
        .filter(|name| !name.is_empty());
    match name {
        Some(name) => json!({"type": "face", "at": pt(point), "name": name}),
        None => json!({"face": pt(point)}),
    }
}

pub(crate) fn is_straight_edge(s: &Session, sel: &Sel) -> bool {
    let Sel::Edge { body, index, .. } = sel else { return false };
    let Some(b) = crate::open_meshing::session_world(s).body(body).cloned() else { return false };
    let m = b.mesh();
    let Some(e) = m.edges.get(*index) else { return false };
    let (Some(a), Some(z)) = (e.first().copied(), e.last().copied()) else { return false };
    let Some(dir) = (z - a).normalized() else { return false };
    let tol = 1e-6 * a.dist(z).max(1.0);
    e.iter().all(|p| (*p - a).cross(dir).len() < tol)
}

/// Whether an axis input (`selection::AXIS_PICKS`) takes this pick: an edge or face only where
/// it has an axis (a straight or circular edge, a cylinder, cone or torus face).
pub(crate) fn takes_as_axis(s: &Session, sel: &Sel) -> bool {
    match sel {
        Sel::Edge { .. } => is_straight_edge(s, sel) || round_axis(s, sel).is_some(),
        Sel::Face { .. } => round_axis(s, sel).is_some(),
        _ => true,
    }
}

/// What the Coil's Axis takes: any axis, and a flat end face, which starts the coil at the face's
/// centre along its outward normal (`construct::coil_end_face`).
pub(crate) fn coil_takes_as_axis(s: &Session, sel: &Sel) -> bool {
    takes_as_axis(s, sel) || coil_end_face(s, sel).is_some()
}

/// A flat face picked as a Coil's start: its centre, outward normal and the diameter of its round
/// outline when it has one. `None` for any other pick.
fn coil_end_face(s: &Session, sel: &Sel) -> Option<(Vec3, Vec3, Option<f64>)> {
    let Sel::Face { body, index, point } = sel else { return None };
    planar_face(s, body, *index)?;
    let st = crate::open_meshing::session_world(s);
    solidcraft_engine::kernel::guard("coil end face", || Ok(solidcraft_engine::doc::construct::coil_end_face(&st, *point, &None).ok().flatten()))
        .ok()
        .flatten()
}

/// A circular edge, a cylinder face or a round end face picked as a Coil's axis sets its Diameter
/// field to the circle's, which can be typed over afterwards.
fn coil_diameter_from_pick(s: &Session, kind: &mut Kind, sel: &Sel) {
    let Kind::Primitive { cmd: "solid.coil", fields, .. } = kind else { return };
    let diameter = match sel {
        Sel::Edge { body, index, .. } => edge_circle(s, body, *index).map(|(_, _, r)| 2.0 * r),
        Sel::Face { body, index, .. } => coil_end_face(s, sel).and_then(|(_, _, d)| d).or_else(|| {
            let st = crate::open_meshing::session_world(s);
            let b = st.body(body)?;
            match solidcraft_engine::kernel::guard("coil face diameter", || Ok(solidcraft_engine::kernel::face_surface(&b.body, *index)))
                .ok()
                .flatten()?
            {
                solidcraft_engine::kernel::FaceSurface::Cylinder { radius, .. } => Some(2.0 * radius),
                _ => None,
            }
        }),
        _ => None,
    };
    if let Some(d) = diameter.filter(|d| d.is_finite() && *d > 0.0)
        && let Some(field) = fields.iter_mut().find(|(key, _)| *key == "diameter")
    {
        field.1 = crate::length_input::model(&s.doc, d);
    }
}

/// A sketch curve picked as a revolve axis.
///
/// The highlight and the angle handle follow [`axis_of`] (the sketch the pick names, or the
/// active sketch when it does not). Eval resolves a bare curve id on the profile sketch, and
/// curve ids repeat from sketch to sketch (#3726), so that line can be a different edge — often
/// the opposite side of a rectangle. Keep the id when the profile sketch's line is the
/// highlighted one, so a same-sketch axis stays a sketch line. When the pick names another sketch,
/// name its owner as `{sketch, curve}`: the revolve resolves the line in that sketch and follows
/// it when that sketch is edited (#6548). Otherwise pass the highlighted line as `{origin, dir}`
/// in world coordinates (the command stores it in the component frame).
/// A face profile has no sketch yet — its generated sketch numbers edges from `l1` again — so
/// that pick is always the geometric line.
pub(crate) fn sketch_curve_axis(app: &SolveApp, sel: &Sel, profile_sketch: Option<u64>) -> Result<Value, String> {
    let Sel::SketchCurve { id, sketch } = sel else { return axis_param(app, sel) };
    let (origin, dir) = axis_of(app, sel).ok_or(AXIS_PICK)?;
    if !origin.is_finite() || !dir.is_finite() {
        return Err(AXIS_PICK.into());
    }
    if let Some(owner) = sketch.filter(|owner| Some(*owner) != profile_sketch) {
        return Ok(json!({"sketch": owner, "curve": id}));
    }
    let same = profile_sketch.and_then(|sketch| profile_axis_line(app, sketch, id)).is_some_and(|line| same_axis(line, (origin, dir)));
    if same { Ok(json!(id)) } else { Ok(json!({"origin": pt(origin), "dir": pt(dir)})) }
}

/// The shared axis-pick serializer for Revolve and Coil. Sketch lines keep their owner so
/// repeated curve ids in different sketches cannot select a different axis on evaluation.
fn selected_axis_param(app: &SolveApp, sel: &Sel, profile_sketch: Option<u64>) -> Result<Value, String> {
    match sel {
        Sel::Axis { name, feature } => Ok(json!(Sel::pick_key(name, *feature))),
        Sel::SketchCurve { .. } => sketch_curve_axis(app, sel, profile_sketch),
        _ => axis_param(app, sel),
    }
}

/// A picked world axis is a persistent reference. A typed X, Y or Z is a direction at the base.
fn coil_axis_param(app: &SolveApp, sel: &Sel, profile_sketch: Option<u64>) -> Result<Value, String> {
    match sel {
        Sel::Axis { name, .. } if matches!(name.as_str(), "X" | "Y" | "Z") => Ok(json!({"type":"world","axis":name})),
        Sel::Edge { body, index, point } => {
            let s = &app.session;
            let state = s.model.state();
            let doc = s.placed_document();
            let (_, source, _, path, frame) = doc.body_frames_with_source(&state).into_iter().find(|(world, ..)| world == body).ok_or(AXIS_PICK)?;
            let source_body = state.body(&source).ok_or(AXIS_PICK)?;
            if source_body.body.is_mesh() {
                return axis_param(app, sel);
            }
            let name =
                solidcraft_engine::doc::naming::edge_names(source_body).into_iter().nth(*index).filter(|name| !name.is_empty()).ok_or(AXIS_PICK)?;
            let inverse = solidcraft_kernel::affine::inverse(&frame).map_err(|_| AXIS_PICK)?;
            let at = solidcraft_kernel::affine::apply_point(&inverse, (*point).into());
            Ok(json!({"type":"placed_edge", "body":source, "path":path, "at":at, "name":name}))
        }
        Sel::Face { body, index, point } if round_axis(&app.session, sel).is_none() && coil_end_face(&app.session, sel).is_some() => {
            Ok(clicked_face_ref(app, body, *index, *point))
        }
        Sel::SketchCurve { id, .. } => {
            let owner = picks_sketch(app, std::slice::from_ref(sel), None);
            let state = crate::open_meshing::session_world(&app.session);
            if owner.and_then(|owner| state.sketch(owner)).is_some_and(|sketch| sketch.sketch.wire_index(id).is_some()) {
                // A straight 3D wire supplies its line in world coordinates.
                axis_param(app, sel)
            } else {
                sketch_curve_axis(app, sel, profile_sketch)
            }
        }
        _ => selected_axis_param(app, sel, profile_sketch),
    }
}

/// Preview a picked Coil model edge with the same world direction as evaluation.
pub(crate) fn coil_axis_preview(app: &SolveApp, sel: &Sel) -> Option<(Vec3, Vec3)> {
    if let Some((centre, normal, _)) = coil_end_face(&app.session, sel) {
        return Some((centre, normal));
    }
    let (origin, dir) = axis_of(app, sel)?;
    let dir = match sel {
        Sel::Edge { body, .. } if !is_mesh_body(&app.session, body) => solidcraft_engine::doc::construct::canonical_dir(dir),
        _ => dir,
    };
    Some((origin, dir))
}

/// The world line of curve `id` on `sketch`, when that curve is a line.
fn profile_axis_line(app: &SolveApp, sketch: u64, id: &str) -> Option<(Vec3, Vec3)> {
    let st = app.session.world_state().ok()?;
    let ss = st.sketch(sketch)?;
    let c = ss.sketch.curves.get(ss.sketch.curve_index(id)?)?;
    let solidcraft_engine::sketch::CurveKind::Line { a, b } = c.kind else { return None };
    let pa = ss.plane.to_world(ss.sketch.point(a)?);
    let pb = ss.plane.to_world(ss.sketch.point(b)?);
    let dir = (pb - pa).normalized()?;
    (pa.is_finite() && dir.is_finite()).then_some((pa, dir))
}

/// Whether two world lines are the same axis: parallel, and no gap between them.
fn same_axis((o1, d1): (Vec3, Vec3), (o2, d2): (Vec3, Vec3)) -> bool {
    let (Some(d1), Some(d2)) = (d1.normalized(), d2.normalized()) else { return false };
    if d1.dot(d2).abs() <= 1.0 - 1e-9 {
        return false;
    }
    let sep = (o2 - o1).cross(d1).len();
    sep <= 1e-6 * (1.0 + o1.len() + o2.len())
}

/// An axis input's pick as a command's `axis`: a world axis or construction axis by name, a
/// circular edge or round face by reference, anything else (a sketch line, a straight edge) as
/// its line.
pub(crate) fn axis_param(app: &SolveApp, sel: &Sel) -> Result<Value, String> {
    if let Sel::Axis { name, feature } = sel {
        return Ok(json!(Sel::pick_key(name, *feature)));
    }
    if let Some(r) = round_axis_ref(app, sel) {
        return Ok(r);
    }
    let (o, dir) = axis_of(app, sel).ok_or(AXIS_PICK)?;
    Ok(json!({"origin": pt(o), "dir": pt(dir)}))
}

/// The straight edge a circular pattern was saved turning about, still the axis pick of its
/// dialog: sent back as the reference to the edge, so OK on an unchanged form keeps the pattern
/// following the edge. A straight edge picked new stays a fixed line (`axis_param`).
fn kept_straight_edge_axis(app: &SolveApp, d: &Dialog, sel: &Sel) -> Option<Value> {
    let (id, _) = d.editing?;
    // In the world, as the form was filled: the pick is compared with where the form found it.
    let mut f = app.session.doc.feature(id)?.clone();
    pattern_to_world(&app.session, &mut f);
    let FeatureKind::Pattern { pattern: PatternKind::Circular { axis_ref: Some(saved), .. }, .. } = &f.kind else {
        return None;
    };
    (is_straight_edge(&app.session, sel) && model_axis_sel(&app.session, saved).as_ref() == Some(sel))
        .then(|| serde_json::to_value(saved).ok())
        .flatten()
}

const AXIS_PICK: &str =
    "the axis must be an origin or construction axis, a sketch line, a straight or circular edge, or a cylinder, cone or torus face";

/// Which profiles of a sketch a profile selection means.
pub(crate) fn profile_indices(ss: &solidcraft_engine::doc::SolvedSketch, sel: &ProfileSel) -> Vec<usize> {
    let ps = &ss.profiles;
    let mut indices: Vec<usize> = match sel {
        ProfileSel::All => (0..ps.len()).collect(),
        ProfileSel::Indices { indices } => indices.iter().copied().filter(|i| *i < ps.len()).collect(),
        ProfileSel::OffsetBoundaries { .. }
        | ProfileSel::WholeBoundaries { .. }
        | ProfileSel::TextRegions { .. }
        | ProfileSel::LinkedFaces { .. }
        | ProfileSel::DrawnMaterial => solidcraft_engine::doc::profile_selection_indices(ss, sel).unwrap_or_default(),
        // The regions the feature builds, also those a change of the regions left to the closest
        // match (#22548): re-saving the dialog must not drop them.
        ProfileSel::SidedCurves { .. } | ProfileSel::Mixed { .. } => {
            solidcraft_engine::doc::profile_selection_indices_lenient(ss, sel).map(|(found, _)| found).unwrap_or_default()
        }
        ProfileSel::Curves { loops, sides } => loops
            .iter()
            .enumerate()
            .flat_map(|(k, l)| {
                // Each loop with its own saved sides, which pick its region when a change made a
                // twin bounded by the same curves (#23291).
                let sides = if sides.len() == loops.len() { sides.get(k).cloned().into_iter().collect() } else { Vec::new() };
                // A loop no region has exactly any more shows what the feature builds from it (#29098).
                match solidcraft_engine::doc::profile_selection_indices_lenient(ss, &ProfileSel::Curves { loops: vec![l.clone()], sides }) {
                    Ok((found, notes)) if notes.is_empty() => found.into_iter().take(1).collect(),
                    Ok((found, _)) => found,
                    Err(_) => Vec::new(),
                }
            })
            .collect(),
        ProfileSel::Points { points } => points.iter().filter_map(|q| solidcraft_engine::doc::sketch::profile_at_point(ps, *q)).collect(),
    };
    // Saved places or curve references can converge on one region after a sketch changes.
    // Refill bypasses SelInput::toggle, so keep each resolved region only once here.
    let mut seen = std::collections::BTreeSet::new();
    indices.retain(|index| seen.insert(*index));
    indices
}

thread_local! {
    /// A dialog is being filled from a feature: its points are in component frames.
    static REFILL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The point being looked up is in the world already (an edge or face found by its name in
    /// the placed model), not a point stored in a body's frame.
    static POINT_SHOWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While filling a dialog from a feature (dropped at the end).
struct Refill;

impl Refill {
    fn start() -> Refill {
        REFILL.with(|r| r.set(true));
        Refill
    }
}

impl Drop for Refill {
    fn drop(&mut self) {
        REFILL.with(|r| r.set(false));
    }
}

/// While a lookup that already holds world coordinates asks the helpers below: they read a
/// refill's points as saved and place them (`stored_on`), so a point that is in the world
/// already must not be placed again. The refill comes back when this is dropped.
struct WorldRefill(bool);

impl WorldRefill {
    fn start() -> WorldRefill {
        WorldRefill(REFILL.with(|r| r.replace(false)))
    }
}

impl Drop for WorldRefill {
    fn drop(&mut self) {
        REFILL.with(|r| r.set(self.0));
    }
}

/// A point stored in a feature, as it shows on world body `body`: features keep their picks in
/// the frame of the body they were on, so each body's placement takes the point to the world
/// (a moved component, a pasted instance). Other points are the world already.
fn stored_on(frames: &Option<Vec<(String, solidcraft_engine::doc::Mat)>>, body: &str, p: Vec3) -> Vec3 {
    frames.as_ref().and_then(|f| f.iter().find(|(n, _)| n == body)).map(|(_, m)| solidcraft_engine::doc::apply_point(m, p)).unwrap_or(p)
}

/// Body placements while filling a dialog from a feature (when anything is placed).
fn stored_frames(s: &Session) -> Option<Vec<(String, solidcraft_engine::doc::Mat)>> {
    if !REFILL.with(std::cell::Cell::get) || POINT_SHOWN.with(std::cell::Cell::get) || !solidcraft_engine::frames::placed(s) {
        return None;
    }
    let st = s.model.state();
    Some(s.doc.body_frames(&st).into_iter().map(|(w, _, _, m)| (w, m)).collect())
}

/// The edge of a visible body through (or nearest) a point.
pub(crate) fn edge_sel(s: &Session, p0: Vec3) -> Option<Sel> {
    edge_sel_on(s, None, p0)
}

/// [`edge_sel`], searching only the body called `only` when given (a pick saved on that body).
/// Matches the exact world name when present, else any placed occurrence whose definition name is
/// `only` (for bodies under a nested or repeated occurrence such as `Sheet (Assembly/Leaf)`).
pub(crate) fn edge_sel_on(s: &Session, only: Option<&str>, p0: Vec3) -> Option<Sel> {
    let st = crate::open_meshing::session_world(s);
    let frames = stored_frames(s);
    let exact_world = only.is_some_and(|n| st.bodies.iter().any(|b| b.name == n));
    let mut best: Option<(f64, Sel)> = None;
    for b in st.bodies.iter().filter(|b| match only {
        None => true,
        Some(n) if exact_world => b.name == n,
        Some(n) => b.definition_name() == n,
    }) {
        let p = stored_on(&frames, &b.name, p0);
        let m = b.mesh();
        for (i, e) in m.edges.iter().enumerate() {
            let d = e.windows(2).map(|w| p.dist_to_segment(w[0], w[1])).fold(f64::INFINITY, f64::min);
            if best.as_ref().is_none_or(|(bd, _)| d < *bd) {
                best = Some((d, Sel::Edge { body: b.name.clone(), index: i, point: p }));
            }
        }
    }
    best.map(|x| x.1)
}

#[cfg(test)]
thread_local! {
    /// The bodies [`face_sel_on`] measured triangles of, on this thread (a test counts them).
    pub(crate) static FACE_BODIES_SCANNED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Measure every body, as before the boxes (a bench times both).
    pub(crate) static FACE_SCAN_ALL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The body face containing a point (nearest triangle).
pub(crate) fn face_sel(s: &Session, p0: Vec3) -> Option<Sel> {
    face_sel_on(s, None, p0)
}

/// [`face_sel`] of a point already where the model shows it (a saved point a feature's own frame
/// has placed), so a refill does not place it again.
pub(crate) fn face_sel_shown(s: &Session, p0: Vec3) -> Option<Sel> {
    let _world = WorldRefill::start();
    face_sel(s, p0)
}

/// [`face_sel`], searching only the body called `only` when given (a pick saved on that body).
pub(crate) fn face_sel_on(s: &Session, only: Option<&str>, p0: Vec3) -> Option<Sel> {
    use solidcraft_engine::kernel::{self, FaceSurface};

    if !p0.is_finite() {
        return None;
    }
    let st = crate::open_meshing::session_world(s);
    let frames = stored_frames(s);
    let mut best: Option<(f64, &solidcraft_engine::doc::ModelBody, usize, Vec3)> = None;
    let bodies: Vec<_> = st.bodies.iter().filter(|b| only.is_none_or(|n| b.name == n)).map(|b| (b, stored_on(&frames, &b.name, p0))).collect();
    // No face further than the tolerance below is taken (at most a body's chord tolerance and
    // rounding): twice the widest one. A body whose box lies further holds no such face, so its
    // triangles are not measured. A point that is not finite in some body's frame scans them all.
    let reach = if bodies.iter().all(|(_, p)| p.is_finite()) {
        2.0 * bodies.iter().map(|(b, p)| b.display_tol().max(1e-3) + 1e-6 * p.len()).fold(0.0, f64::max)
    } else {
        f64::INFINITY
    };
    #[cfg(test)]
    let reach = if FACE_SCAN_ALL.with(std::cell::Cell::get) { f64::INFINITY } else { reach };
    for &(b, p) in &bodies {
        if b.mesh_bounds().distance_to(p) > reach {
            continue;
        }
        #[cfg(test)]
        FACE_BODIES_SCANNED.with(|n| n.set(n.get() + 1));
        let m = b.mesh();
        for (t, f) in m.triangles.iter().zip(&m.tri_face) {
            let Some([a, bb, c]) = m.tri(t) else { continue };
            let d = crate::preview::point_triangle_dist(p, a, bb, c);
            if best.as_ref().is_none_or(|(bd, _, _, _)| d < *bd) {
                best = Some((d, b, *f as usize, p));
            }
        }
    }
    let (d, body, index, point) = best?;
    let surface = kernel::guard("refill face surface", || Ok(kernel::face_surface(&body.body, index))).ok().flatten();
    // A curved face's viewport pick can be a full chord tolerance from the reference
    // facets. Planar and unclassified faces keep the tight limit so a stale pick cannot
    // silently select a nearby plane, including a flat cap on an otherwise curved body.
    let tolerance = match surface {
        Some(FaceSurface::Plane { .. }) | None => 1e-3,
        Some(_) => body.display_tol(),
    } + 1e-6 * point.len();
    (d <= tolerance).then(|| Sel::Face { body: body.name.clone(), index, point })
}

/// Resolve a stored name on the current input body before placing its pick in the viewport.
/// Keep the resolved index: a face point can lie on a boundary shared with another face.
pub(crate) fn named_refill(s: &Session, body: Option<&str>, name: &str, point: Vec3, edge: bool) -> Option<Sel> {
    named_refill_in(s, body, name, point, edge, false)
}

/// A saved face pick names its body independently; never fall back to another body.
pub(crate) fn named_refill_on_body(s: &Session, body: &str, name: &str, point: Vec3) -> Option<Sel> {
    named_refill_in(s, Some(body), name, point, false, true)
}

fn named_refill_in(s: &Session, body: Option<&str>, name: &str, point: Vec3, edge: bool, strict: bool) -> Option<Sel> {
    use solidcraft_engine::doc::naming;

    if name.is_empty() {
        return None;
    }
    let st = s.model.state();
    let (source, index, point) = if edge {
        let (b, hit) = st
            .bodies
            .iter()
            .filter(|b| body.is_none_or(|name| b.name == name))
            .filter_map(|b| naming::locate_edge(b, name, point).ok().map(|hit| (b, hit)))
            .min_by(|(_, a), (_, b)| a.point.dist(point).total_cmp(&b.point.dist(point)))?;
        (b, hit.edge, hit.point)
    } else if let Some((b, (index, point))) = body.and_then(|n| st.body(n)).and_then(|b| naming::face_on_body(b, name, point).map(|hit| (b, hit))) {
        (b, index, point)
    } else if strict {
        return None;
    } else {
        let hit = naming::locate_face(&st, name, point)?;
        (st.bodies.get(hit.body)?, hit.face, hit.point)
    };
    world_sel(s, &st, source, index, point, edge)
}

/// Edge `i` of blend `f` (picked at `edges`, on `body` when it names one) as evaluating the blend
/// finds it by the edge's stored name: the named edge, or the edge that took its place when an
/// upstream edit moved a cut off one of its faces. The stale pick would select a corner where
/// three edges meet, or another edge, and the dialog could not be confirmed.
fn blend_edge_refill(
    s: &Session,
    f: &solidcraft_engine::doc::Feature,
    body: Option<&str>,
    edges: &[solidcraft_engine::doc::Position],
    i: usize,
) -> Option<Sel> {
    let st = s.model.state();
    let point = edges.get(i)?.0;
    let (b, hit) = st
        .bodies
        .iter()
        .filter(|b| body.is_none_or(|name| b.name == name))
        .filter_map(|b| solidcraft_engine::doc::blend_edge_by_name(b, f, edges, i).map(|hit| (b, hit)))
        .min_by(|(_, a), (_, b)| a.point.dist(point).total_cmp(&b.point.dist(point)))?;
    world_sel(s, &st, b, hit.edge, hit.point, true)
}

/// The selection of face or edge `index` of model body `source` (in state `st`) at `point`, in
/// the world's frame.
fn world_sel(
    s: &Session,
    st: &solidcraft_engine::doc::ModelState,
    source: &solidcraft_engine::doc::ModelBody,
    index: usize,
    point: Vec3,
    edge: bool,
) -> Option<Sel> {
    let (body, point) = s
        .doc
        .body_frames_with_source(st)
        .into_iter()
        .find(|(_, definition, _, _, _)| definition == source.definition_name())
        .map(|(world, _, _, _, frame)| (world, solidcraft_engine::doc::apply_point(&frame, point)))
        .unwrap_or_else(|| (source.name.clone(), point));
    crate::open_meshing::session_world(s).body(&body)?;
    Some(if edge { Sel::Edge { body, index, point } } else { Sel::Face { body, index, point } })
}

/// A feature's face picks, searched only on the body the feature names (where the command finds
/// them again), or on every body when it names none or none is called that. Searched on every
/// body, a point stored in a component's frame also lies on a body whose own frame puts the same
/// face there, such as a second placement or a root body at the component's origin, and the
/// nearest of them could be that other body (#15903).
fn body_face_sels(s: &Session, body: Option<&str>, faces: &[solidcraft_engine::doc::FacePick]) -> Vec<Sel> {
    let only = body.filter(|name| crate::open_meshing::session_world(s).body(name).is_some());
    faces.iter().filter_map(|p| face_sel_on(s, only, p.0)).collect()
}

/// [`face_sel`] for a face a feature saved on `body`: when another body answers at the point (one
/// touching it there, or lying on it), the face on `body` instead.
pub(crate) fn saved_face_sel(s: &Session, body: Option<&str>, p: Vec3) -> Option<Sel> {
    let hit = face_sel(s, p);
    match body.filter(|name| crate::open_meshing::session_world(s).body(name).is_some()) {
        Some(own) if !matches!(&hit, Some(Sel::Face { body, .. }) if body == own) => face_sel_on(s, Some(own), p),
        _ => hit,
    }
}

fn emboss_face_sel(s: &Session, component: u64, face: &solidcraft_engine::doc::EmbossFace, persistent: &str) -> Option<Sel> {
    let source = s.model.state();
    let body = source.body(&face.body)?;
    let index = solidcraft_engine::doc::naming::face_names(body).iter().position(|name| name == persistent)?;
    let owner = s.doc.model_body_component(body);
    let world_name = s.doc.world_body_name(&source, &face.body, owner, &face.path);
    let author = solidcraft_engine::doc::EmbossFace::component_frame(&s.doc, component, &face.author_path).ok()?;
    let point = solidcraft_engine::doc::apply_point(&author, face.at.0);
    crate::open_meshing::session_world(s).body(&world_name)?;
    Some(Sel::Face { body: world_name, index, point })
}

/// The construct tools that take only picks (#2474, #2494): their command, dialog title and
/// inputs as (label, what it accepts, parameter, whether it takes any number of picks). Offset
/// Plane, Midplane, Plane Along Path and Plane At Angle have dialogs of their own.
///
/// An input that takes any number of picks fills a list parameter: everything picked goes into
/// it, in the order it was picked. Only the average of points does, and its order means nothing.
fn construct_picks(id: &str) -> Option<(&'static str, &'static str, &'static [(&'static str, Accept, &'static str, bool)])> {
    const PLANE: Accept = PLANES | PLANAR_FACES;
    const POINT: Accept = selection::VERTICES | selection::POINTS | selection::CONSTRUCTION_POINTS | selection::SNAP_POINTS | selection::CLOUD_POINTS;
    const LINE: Accept = EDGES | AXES;
    const CURVE: Accept = EDGES | CURVES;
    Some(match id {
        "construct.axis.through_cylinder" => ("construct.axis.through_cylinder", "AXIS THROUGH CYLINDER", &[("Face", FACES | EDGES, "face", false)]),
        "construct.axis.normal_to_face" => (
            "construct.axis.normal_to_face",
            "AXIS PERPENDICULAR TO FACE OR PLANE",
            &[("Face or plane", FACES | PLANES, "face", false), ("Point", POINT, "point", false)],
        ),
        "construct.axis.two_planes" => {
            ("construct.axis.two_planes", "AXIS THROUGH TWO PLANES", &[("First plane", PLANE, "a", false), ("Second plane", PLANE, "b", false)])
        }
        "construct.axis.two_points" => {
            ("construct.axis.two_points", "AXIS THROUGH TWO POINTS", &[("First point", POINT, "a", false), ("Second point", POINT, "b", false)])
        }
        "construct.axis.edge" => ("construct.axis.edge", "AXIS THROUGH EDGE", &[("Edge", LINE, "edge", false)]),
        "construct.point.vertex" => ("construct.point.vertex", "POINT AT VERTEX", &[("Point", POINT, "point", false)]),
        "construct.point.two_edges" => (
            "construct.point.two_edges",
            "POINT THROUGH TWO EDGES",
            &[("First edge", CURVE | AXES, "a", false), ("Second edge", CURVE | AXES, "b", false)],
        ),
        "construct.point.three_planes" => (
            "construct.point.three_planes",
            "POINT THROUGH THREE PLANES",
            &[("First plane", PLANE, "a", false), ("Second plane", PLANE, "b", false), ("Third plane", PLANE, "c", false)],
        ),
        "construct.point.center" => ("construct.point.center", "POINT AT CENTER", &[("Circle or sphere", FACES | CURVE, "of", false)]),
        "construct.point.edge_plane" => {
            ("construct.point.edge_plane", "POINT AT EDGE AND PLANE", &[("Edge", CURVE | AXES, "edge", false), ("Plane", PLANE, "plane", false)])
        }
        "construct.point.along_path" => ("construct.point.along_path", "POINT ALONG PATH", &[("Path", CURVE, "path", false)]),
        "construct.point.average" => ("construct.point.average", "POINT AT AVERAGE OF POINTS", &[("Points", POINT, "points", true)]),
        "construct.plane.axis_point" => (
            "construct.plane.axis_point",
            "cmd.construct.plane.axis_point",
            &[("Axis", LINE | CURVES, "axis", false), ("Point", POINT, "point", false)],
        ),
        "construct.plane.two_edges" => {
            ("construct.plane.two_edges", "PLANE THROUGH TWO EDGES", &[("First edge", LINE, "a", false), ("Second edge", LINE, "b", false)])
        }
        "construct.plane.three_points" => (
            "construct.plane.three_points",
            "PLANE THROUGH THREE POINTS",
            &[("First point", POINT, "a", false), ("Second point", POINT, "b", false), ("Third point", POINT, "c", false)],
        ),
        "construct.plane.perpendicular" => {
            ("construct.plane.perpendicular", "PERPENDICULAR PLANE", &[("Plane", PLANE, "plane", false), ("Line", LINE, "line", false)])
        }
        "construct.plane.square_to_line" => (
            "construct.plane.square_to_line",
            "cmd.construct.plane.square_to_line",
            &[("Line", LINE | CURVES, "line", false), ("Point", POINT, "point", false)],
        ),
        _ => return None,
    })
}

/// Is `body` an imported mesh body (no B-rep, so no vertices of its own)?
fn is_mesh_body(s: &Session, body: &str) -> bool {
    crate::open_meshing::session_world(s).body(body).is_some_and(|b| b.body.is_mesh())
}

/// A dialog pick as a construction reference (`construct.*`'s `{face|edge|vertex: [x,y,z]}`,
/// `{plane}`, `{axis}` or `{sketch, point|curve}`).
pub(crate) fn construct_ref(app: &SolveApp, sel: &Sel) -> Result<Value, String> {
    Ok(match sel {
        Sel::Face { point, .. } => json!({"face": pt(*point)}),
        Sel::Edge { point, .. } => json!({"edge": pt(*point)}),
        Sel::Vertex { body, point } if is_mesh_body(&app.session, body) => json!({"point": pt(*point)}),
        Sel::PointCloudPoint { point, .. } => json!({"point": pt(*point)}),
        Sel::Vertex { body, point } => match crate::snap_wake::snapped(app, *point) {
            Some((item, snap)) => snap_ref(app, item, snap)?,
            // The origin (the Browser's O, or the viewport's origin point) is the origin, as
            // Scale sends it: as a vertex it read as the nearest body corner (#31991). A snap
            // woken there (a sketch line's middle) keeps its own reference, above.
            None if body.is_empty() && *point == Vec3::ZERO => json!({"type": "origin"}),
            None => json!({"vertex": pt(*point)}),
        },
        Sel::Plane { name, feature } => json!({"plane": Sel::pick_key(name, *feature)}),
        Sel::Axis { name, feature } => json!({"axis": Sel::pick_key(name, *feature)}),
        Sel::ConstructionPoint { name, feature } => json!({"construct_point": Sel::pick_key(name, *feature)}),
        // Picked across sketches as "<sketch id>:<point id>".
        Sel::SketchPoint { id } => match id.split_once(':').and_then(|(sk, p)| Some((sk.parse::<u64>().ok()?, p))) {
            Some((sketch, point)) => json!({"sketch": sketch, "point": point}),
            None => return Err("pick the point in the viewport".into()),
        },
        Sel::SketchCurve { id, sketch: Some(sketch) } => json!({"sketch": sketch, "curve": id}),
        Sel::SketchCurve { id, .. } => {
            let st = crate::open_meshing::session_world(&app.session);
            if let Some(sketch) = app.session.active_sketch.filter(|&sid| sketch_holds_curve(&st, sid, id)) {
                json!({"sketch": sketch, "curve": id})
            } else {
                let sketches: Vec<u64> = st
                    .sketches
                    .iter()
                    .filter(|ss| ss.sketch.curve_index(id).is_some() || ss.sketch.wire_index(id).is_some())
                    .map(|ss| ss.feature)
                    .collect();
                match sketches.as_slice() {
                    [sketch] => json!({"sketch": sketch, "curve": id}),
                    _ => return Err("pick a model edge, or a sketch curve in only one sketch".into()),
                }
            }
        }
        _ => return Err("this pick can't be used here".into()),
    })
}

/// A snap point picked for a construction (#11228), as a reference that follows the model: a
/// centre or middle as `{type: snap}` on the edge, face or sketch curve that offered it, an end
/// as the vertex or sketch point there.
fn snap_ref(app: &SolveApp, item: &Sel, snap: &solidcraft_engine::snap::SnapPoint) -> Result<Value, String> {
    use solidcraft_engine::snap::SnapKind;
    let kind = match snap.kind {
        SnapKind::Centre => "centre",
        SnapKind::Middle => "middle",
        // No exact centre of a face's area yet: kept where it was picked.
        SnapKind::FaceCentre => return Ok(json!({"point": pt(snap.at)})),
        SnapKind::End | SnapKind::Vertex => {
            return match item {
                Sel::ExternalSketchCurve { sketch, .. } => sketch_point_at(app, *sketch, snap.at)
                    .map(|point| json!({"sketch": sketch, "point": point}))
                    .ok_or_else(|| "pick the sketch point itself".to_string()),
                _ => Ok(json!({"vertex": pt(snap.at)})),
            };
        }
    };
    let of = match item {
        Sel::Edge { point, .. } => json!({"type": "edge", "at": pt(*point)}),
        Sel::Face { point, .. } => json!({"type": "face", "at": pt(*point)}),
        Sel::ExternalSketchCurve { sketch, id } => json!({"type": "sketch_curve", "sketch": sketch, "curve": id}),
        _ => return Err("this pick can't be used here".into()),
    };
    Ok(json!({"type": "snap", "of": of, "kind": kind, "at": pt(snap.at)}))
}

/// The id of the point of sketch `sketch` at world point `at`.
fn sketch_point_at(app: &SolveApp, sketch: u64, at: Vec3) -> Option<String> {
    let st = app.session.world_state().ok()?;
    let ss = st.sketch(sketch)?;
    let tol = 1e-6 * (1.0 + at.len());
    ss.sketch
        .points
        .iter()
        .enumerate()
        .find(|(i, _)| ss.sketch.point(*i).is_some_and(|q| ss.plane.to_world(q).dist(at) <= tol))
        .map(|(_, p)| p.id.clone())
}

/// The authoring XY frame for a plane made with only an axis. A missing picked base
/// is not an automatic one. An edited numeric axis may have no pick to display.
pub(crate) fn one_axis_angle_plane(s: &Session, d: &Dialog) -> Option<cad_values::Plane> {
    if !matches!(d.kind, Kind::AnglePlane { .. }) || d.extra.contains_key("base") || !sels(d, 0).is_empty() {
        return None;
    }
    match sels(d, 1).first() {
        Some(Sel::Axis { .. }) => {}
        None if d.extra.contains_key("axis") && d.editing.is_some() => {}
        _ => return None,
    }
    let Some((id, _)) = d.editing else { return Some(cad_values::Plane::XY) };
    let f = s.doc.feature(id)?;
    let FeatureKind::ConstructionPlane { plane } = &f.kind else { return None };
    let PlaneRef::AtAngle { base, auto_base: true, .. } = plane.unreversed().0 else { return None };
    let xy = match &**base {
        PlaneRef::Custom { plane } => *plane,
        _ => cad_values::Plane::XY,
    };
    if f.component == 0 { Some(xy) } else { solidcraft_engine::doc::map_plane(&feature_frame(s, f.component), &xy) }
}

/// Whether a Plane at Angle dialog builds from one sketch line (#17274): no plane is picked, so
/// the sketch line in Axis places the plane by itself. (A body edge alone is the AnglePlane arm's
/// own `edge_only` form, #20233.) Only a new plane, or one saved from one sketch line: a plane
/// saved from a plane and an axis whose plane is gone never turns into this kind of plane.
pub(crate) fn one_line_angle_plane(s: &Session, d: &Dialog) -> bool {
    let saved_from_one_line = |id: u64| {
        s.doc.feature(id).is_some_and(|f| matches!(&f.kind, FeatureKind::ConstructionPlane { plane } if plane.unreversed().0.one_line().is_some()))
    };
    matches!(d.kind, Kind::AnglePlane { .. })
        && sels(d, 0).is_empty()
        && match (sels(d, 1).first(), d.editing) {
            (Some(Sel::SketchCurve { .. }), None) => true,
            // Edit Feature: a new sketch line, or the saved one it can't show, only for a plane
            // saved from one sketch line.
            (Some(Sel::SketchCurve { .. }) | None, Some((id, _))) => saved_from_one_line(id),
            _ => false,
        }
}

/// Plane at Angle from one sketch line (#17274). The plane goes through the line and, at 0
/// degrees, is square to the line's sketch. The command reads the line, so it decides what is
/// straight.
fn angle_plane_from_line(app: &SolveApp, d: &Dialog, direction_only: bool) -> Result<(&'static str, Value), String> {
    if direction_only {
        return Err("pick a plane: Use axis direction only projects the axis onto it".into());
    }
    let line = match sels(d, 1).first() {
        // A sketch circle or arc has an axis but no line to go through.
        Some(round) if round_axis(&app.session, round).is_some() => return Err("pick a plane, or a sketch line alone".into()),
        Some(pick) => construct_ref(app, pick)?,
        // Edit Feature keeps a saved line it can't show until a new pick replaces it.
        None => d
            .extra
            .get("axis")
            .filter(|axis| axis.get("type").and_then(Value::as_str) == Some("sketch_curve"))
            .cloned()
            .ok_or("select a plane, or a sketch line, first")?,
    };
    Ok(("construct.plane.at_angle", json!({"axis": line})))
}

/// A picked plane or planar face as `construct.plane.*` takes it.
fn plane_arg(app: &SolveApp, sel: Option<&Sel>) -> Result<Value, String> {
    match sel {
        Some(Sel::Plane { name, feature }) => Ok(json!(Sel::pick_key(name, *feature))),
        Some(sketch @ Sel::Feature { .. }) if offset_base_sketch(&app.session, sketch).is_some() => {
            Ok(json!({"sketch": offset_base_sketch(&app.session, sketch)}))
        }
        Some(face @ Sel::Face { .. }) => crate::sketch_attachment_ui::face_plane(app, face).ok_or("the picked face is no longer in the model".into()),
        _ => Err("pick an origin or construction plane, a planar face or a sketch".into()),
    }
}

/// The sketch an Offset Plane's Plane pick stands for: a sketch of the model picked whole (in the
/// Browser, the History or on one of its curves), whose plane the new plane is parallel to.
pub(crate) fn offset_base_sketch(s: &Session, sel: &Sel) -> Option<u64> {
    let Sel::Feature { id } = sel else { return None };
    s.doc.feature(*id).filter(|f| matches!(f.kind, FeatureKind::Sketch { .. })).map(|f| f.id)
}

/// The face an Offset Plane or Plane at Angle dialog was told to use as a fixed plane ("Use fixed
/// plane"), kept in `extra` as the pick it was chosen for: picking another face drops the choice
/// (#29494).
pub(crate) const FIXED_FACE: &str = "fixed_face";

/// The face whose refusal the panel last saw: "Use fixed plane" shows once the refusal has stood a
/// frame with that face picked.
const FIXED_OFFER: &str = "fixed_offer";

/// What the command says when a face can't keep an attachment and a fixed plane would do: the
/// refusal that "Use fixed plane" answers.
const FIXED_PLANE_REMEDY: &str = "\"fixed\": true to the face pick";

/// The commands whose Plane pick (the first input) can be a face taken as a fixed plane.
fn takes_fixed_face(kind: &Kind) -> bool {
    matches!(kind, Kind::OffsetPlane { .. } | Kind::AnglePlane { .. })
}

/// The Plane pick when it is a face, as `extra` keeps it.
fn fixed_plane_face(d: &Dialog) -> Option<Value> {
    if !takes_fixed_face(&d.kind) {
        return None;
    }
    sels(d, 0).first().filter(|sel| matches!(sel, Sel::Face { .. })).and_then(|sel| serde_json::to_value(sel).ok())
}

/// Whether the picked face goes to the command as a fixed plane.
pub(crate) fn plane_face_fixed(d: &Dialog) -> bool {
    fixed_plane_face(d).is_some_and(|face| d.extra.get(FIXED_FACE) == Some(&face))
}

/// Offset Plane or Plane at Angle on a face whose history can't name it: the preview or OK is
/// refused with a fixed plane named as the way out, and the panel offers it as Create Sketch does
/// ("Use fixed plane"). Once chosen, the refusal is cleared, the plane is made from the face's
/// plane as it is now, and the panel says so (#29494).
pub(crate) fn fixed_plane_rows(app: &SolveApp, d: &mut Dialog, host: &mut impl tool_body::ToolBody) {
    use crate::tool_form::Field;
    use tool_body::render;
    // An edited plane made from a fixed plane keeps it (`extra.base`): no face pick to fix.
    if !takes_fixed_face(&d.kind) || d.extra.contains_key("base") {
        return;
    }
    // What a fixed plane does, in the command's own words.
    let explanation = if matches!(d.kind, Kind::AnglePlane { .. }) {
        tr!("ui.angle_plane_use_fixed_plane_explained")
    } else {
        tr!("ui.offset_plane_use_fixed_plane_explained")
    };
    let explained = || Field::hint("fixed_plane_explanation", explanation);
    if plane_face_fixed(d) {
        d.extra.remove(FIXED_OFFER);
        render(host, [explained()]);
        return;
    }
    // The Plane pick was cleared or replaced: the choice was for the face it held, and goes with it.
    d.extra.remove(FIXED_FACE);
    let names_remedy = |error: Option<&String>| error.is_some_and(|error| error.contains(FIXED_PLANE_REMEDY));
    // OK's refusal is for the picks as they are (a new pick clears it).
    let refused_ok = names_remedy(d.error.as_ref());
    let refused = refused_ok || names_remedy(app.preview.error.as_ref());
    let Some(face) = fixed_plane_face(d).filter(|_| refused) else {
        d.extra.remove(FIXED_OFFER);
        return;
    };
    // A live preview's refusal (Plane at Angle) can still be the one for the face picked before,
    // until the next frame previews the new pick: the button waits for a refusal that stands a
    // frame with this face.
    if d.extra.insert(FIXED_OFFER.into(), face.clone()).as_ref() != Some(&face) && !refused_ok {
        host.request_repaint();
        return;
    }
    render(
        host,
        [Field::hint("attachment", tr!("This face cannot provide a durable attachment. Choose another face or explicitly use a fixed plane."))],
    );
    render(host, [explained()]);
    let mut use_fixed = false;
    render(host, [Field::action("fixed_plane", solidcraft_ui_text::tr_label("Use fixed plane"), true, &mut use_fixed)]);
    if use_fixed {
        d.extra.insert(FIXED_FACE.into(), face);
        d.error = None;
    }
}

/// The point an Offset Plane dialog puts its plane through, when one is picked.
pub(crate) fn offset_through_point(d: &Dialog) -> Option<&Sel> {
    if !matches!(d.kind, Kind::OffsetPlane { .. }) {
        return None;
    }
    sels(d, 1).first()
}

/// Pivot pick on Plane at Angle when "Use axis direction only" is on.
pub(crate) fn angle_pivot(d: &Dialog) -> Option<&Sel> {
    if !matches!(d.kind, Kind::AnglePlane { direction_only: true, .. }) {
        return None;
    }
    d.inputs.iter().find(|i| i.label == "Pivot").and_then(|i| i.items.first())
}

/// The axis the Plane at Angle dialog turns about, as the command reads it: the picked axis, a
/// sketch line or an edge, or the axis an edited feature stored (numbers, a name, or a saved
/// reference).
pub(crate) fn angle_axis(app: &SolveApp, d: &Dialog) -> Option<(Vec3, Vec3)> {
    if let Some(sel) = d.inputs.get(1).and_then(|i| i.items.first()) {
        // A sketch line goes to the command as a reference (#28545), and the command turns about
        // it in the direction the model gives every followed axis: the handle turns the same way.
        if matches!(sel, Sel::SketchCurve { .. }) && round_axis(&app.session, sel).is_none() {
            return axis_of(app, sel).map(|(origin, dir)| (origin, solidcraft_engine::doc::construct::canonical_dir(dir)));
        }
        return picked_axis(app, sel);
    }
    let stored = d.extra.get("axis")?;
    // The numbers an edited feature stored: an origin and a direction.
    if let (Some(origin), Some(dir)) = (stored.get("origin"), stored.get("dir"))
        && let (Ok(o), Ok(v)) = (serde_json::from_value::<[f64; 3]>(origin.clone()), serde_json::from_value::<[f64; 3]>(dir.clone()))
    {
        return Some((Vec3::new(o[0], o[1], o[2]), Vec3::new(v[0], v[1], v[2])));
    }
    // A name, or a saved reference the dialog keeps until a new pick replaces it.
    let sel = match stored {
        Value::String(name) => Some(Sel::Axis { name: name.clone(), feature: None }),
        other => {
            use solidcraft_engine::doc::construct::GeoRef;
            let reference = serde_json::from_value::<GeoRef>(other.clone()).ok()?;
            match &reference {
                GeoRef::Axis { feature } => construction_pick(&app.session, feature.0, gone_axis),
                GeoRef::World { axis } => Some(Sel::Axis { name: axis.clone(), feature: None }),
                GeoRef::Datum { datum } => Some(Sel::Axis { name: datum.key(), feature: None }),
                GeoRef::SketchCurve { sketch, curve } => Some(crate::selection::curve_pick(curve, *sketch, app.session.active_sketch)),
                _ => model_axis_sel(&app.session, &reference),
            }
        }
    }?;
    picked_axis(app, &sel)
}

/// A stored point reference back into a dialog pick: a body vertex, sketch point or construction point.
fn point_sel(s: &Session, g: &solidcraft_engine::doc::construct::GeoRef) -> Option<Sel> {
    use solidcraft_engine::doc::construct::GeoRef;
    match g {
        GeoRef::Vertex { at, .. } => match face_sel(s, *at)? {
            Sel::Face { body, .. } => Some(Sel::Vertex { body, point: *at }),
            _ => None,
        },
        GeoRef::SketchPoint { sketch, point } => Some(Sel::SketchPoint { id: format!("{sketch}:{point}") }),
        // Shown where it was picked; the dialog keeps the saved reference (`extra.through`).
        GeoRef::Snap { at, .. } => Some(Sel::Vertex { body: String::new(), point: *at }),
        GeoRef::ConstructPoint { feature } => construction_pick(s, feature.0, gone_point),
        GeoRef::Origin => Some(Sel::Vertex { body: String::new(), point: Vec3::ZERO }),
        GeoRef::Point { p } => Some(Sel::Vertex { body: String::new(), point: *p }),
        _ => None,
    }
}

/// A saved construction reference back into a dialog pick: the feature by its id, under the name
/// it has now (#28953). A feature that is gone is the pick `gone` makes, by the name it had and
/// its id: the reference stays until another pick replaces it, and the command refuses it.
fn construction_pick(s: &Session, feature: u64, gone: fn(String, Option<u64>) -> Sel) -> Option<Sel> {
    Some(s.doc.feature(feature).map_or_else(|| gone(s.doc.feature_label(feature), Some(feature)), solidcraft_engine::browser_find::construction_sel))
}

/// [`construction_pick`]'s pick for an axis that is gone.
fn gone_axis(name: String, feature: Option<u64>) -> Sel {
    Sel::Axis { name, feature }
}

/// [`construction_pick`]'s pick for a construction point that is gone.
fn gone_point(name: String, feature: Option<u64>) -> Sel {
    Sel::ConstructionPoint { name, feature }
}

/// A feature's axis on an edge or round face of the model back into a dialog pick: the edge or
/// face where it is now, resolved the same way evaluation resolves it (`GeoRef::model_axis_pick`).
pub(crate) fn model_axis_sel(s: &Session, g: &solidcraft_engine::doc::construct::GeoRef) -> Option<Sel> {
    use solidcraft_engine::doc::construct::ModelAxisPick;
    match g.model_axis_pick(&crate::open_meshing::session_world(s))? {
        ModelAxisPick::Edge { body, index, point } => Some(Sel::Edge { body, index, point }),
        ModelAxisPick::Face { body, index, point } => Some(Sel::Face { body, index, point }),
    }
}

/// Refill the same axis selection for Revolve and Coil when editing a feature.
pub(crate) fn axis_reference_pick(s: &Session, axis: &AxisRef, profile_sketch: Option<u64>) -> Option<Sel> {
    match axis {
        AxisRef::World { axis } => Some(Sel::Axis { name: axis.to_ascii_uppercase(), feature: None }),
        AxisRef::SketchAxis { axis } => Some(Sel::Axis { name: axis.to_ascii_lowercase(), feature: None }),
        AxisRef::SketchLine { curve, sketch } => Some(crate::selection::curve_pick(curve, sketch.or(profile_sketch)?, s.active_sketch)),
        AxisRef::Model { geo: solidcraft_engine::doc::construct::GeoRef::Datum { datum } } => Some(Sel::Axis { name: datum.key(), feature: None }),
        AxisRef::Model { geo } => model_axis_sel(s, geo),
        AxisRef::Construction { feature } => construction_pick(s, feature.0, gone_axis),
        AxisRef::Line { .. } => None,
    }
}

/// A saved construction reference shown as the pick it stands for. Edit Feature keeps the
/// reference itself until a new pick replaces it, so a fixed point or the origin has a pick too.
fn saved_pick(s: &Session, reference: &solidcraft_engine::doc::construct::GeoRef) -> Option<Sel> {
    use solidcraft_engine::doc::construct::GeoRef;
    Some(match reference {
        GeoRef::World { axis } => Sel::Axis { name: axis.clone(), feature: None },
        GeoRef::Axis { feature } => construction_pick(s, feature.0, gone_axis)?,
        GeoRef::ConstructPoint { feature } => construction_pick(s, feature.0, gone_point)?,
        GeoRef::SketchPoint { sketch, point } => Sel::SketchPoint { id: format!("{sketch}:{point}") },
        GeoRef::SketchCurve { sketch, curve } => Sel::SketchCurve { id: curve.clone(), sketch: Some(*sketch) },
        GeoRef::Vertex { at, .. } => Sel::Vertex { body: String::new(), point: *at },
        GeoRef::Point { p } => Sel::Vertex { body: String::new(), point: *p },
        GeoRef::Origin => Sel::Vertex { body: String::new(), point: Vec3::ZERO },
        GeoRef::Snap { at, .. } => Sel::Vertex { body: String::new(), point: *at },
        GeoRef::Plane { plane } => plane_sel(s, plane)?,
        other => model_axis_sel(s, other)?,
    })
}

/// A stored point reference as the pick it stands for, the vertex on its body where it can be
/// found. Never none: a dialog that keeps the reference itself shows something for each one.
pub(crate) fn point_pick(s: &Session, g: &solidcraft_engine::doc::construct::GeoRef) -> Sel {
    // ponytail: a component O (`Datum`) shows at the origin; its reference is kept as saved.
    point_sel(s, g).or_else(|| saved_pick(s, g)).unwrap_or(Sel::Vertex { body: String::new(), point: Vec3::ZERO })
}

/// A stored construction reference back into a dialog pick.
fn geo_sel(s: &Session, g: &solidcraft_engine::doc::construct::GeoRef) -> Option<Sel> {
    match g {
        solidcraft_engine::doc::construct::GeoRef::Plane { plane } => plane_sel(s, plane),
        solidcraft_engine::doc::construct::GeoRef::Face { at, .. } => face_sel(s, *at),
        _ => None,
    }
}

/// Parting Draft's picked plane (`inputs`' first pick) as its command takes it; `None` with
/// none picked. An origin plane picked is the one shown, as Mirror takes it: the design's XY in a
/// moved component is not that component's own XY. `editing`, the feature being edited.
fn parting_draft_picked_plane(app: &SolveApp, inputs: &[SelInput], editing: Option<u64>) -> Option<Value> {
    let s = &app.session;
    let target = editing.and_then(|id| s.doc.feature(id)).map(|f| f.component).unwrap_or(s.active_component);
    match selection::items(inputs, 0).first() {
        Some(Sel::Plane { name, feature }) => Some(shown_origin_plane_for(app, name, target).unwrap_or_else(|| json!(Sel::pick_key(name, *feature)))),
        sel => plane_value(s, sel),
    }
}

/// [`parting_draft_flat_back`], worked out again only when the plane or body picked, the saved
/// plane, the feature edited, the active component, the design or a placement changes (kept in
/// `cache`; the design by its document, which every edit and undo replaces, and the session's
/// revision, which every placement move counts).
pub(crate) fn parting_draft_flat_back_kept(
    app: &SolveApp,
    cache: &std::cell::RefCell<Option<(String, bool)>>,
    inputs: &[SelInput],
    saved: Option<&Value>,
    editing: Option<u64>,
) -> bool {
    let picks = |i: usize| inputs.get(i).map(|input| input.items.as_slice()).unwrap_or_default();
    let s = &app.session;
    let design = std::sync::Arc::as_ptr(&s.doc) as usize;
    let key = json!([picks(0), picks(1), saved, editing, s.active_component, design, s.revision]).to_string();
    if let Some((kept, answer)) = cache.borrow().as_ref()
        && *kept == key
    {
        return *answer;
    }
    let answer = parting_draft_flat_back(app, inputs, saved, editing);
    *cache.borrow_mut() = Some((key, answer));
    answer
}

/// Whether Parting Draft's plane only touches its body (a flat-back pattern): then there is one
/// side, and Split body has nothing to split. The plane and the body as the command takes them:
/// `saved`, the plane kept from the feature until another is picked (an origin plane by its
/// own name; an explicit one where the view shows it, mapped as a picked one); a picked one built
/// as the command builds it, then mapped into the body's frame as the command maps it; and,
/// `editing` the feature, the body as it was before it.
pub(crate) fn parting_draft_flat_back(app: &SolveApp, inputs: &[SelInput], saved: Option<&Value>, editing: Option<u64>) -> bool {
    let s = &app.session;
    let body = inputs.get(1).and_then(|i| i.items.first()).and_then(|x| match x {
        Sel::Body { name } => Some(name.as_str()),
        _ => None,
    });
    // a saved origin plane's name is the component's own, read as the command reads it; a saved
    // explicit plane is kept where the view shows it, so it is mapped as a picked one is
    match saved {
        Some(name @ Value::String(_)) => return s.parting_draft_flat_back(name, body, editing),
        Some(plane) => return s.parting_draft_flat_back_shown(plane, body, editing),
        None => {}
    }
    parting_draft_picked_plane(app, inputs, editing).is_some_and(|plane| s.parting_draft_flat_back_shown(&plane, body, editing))
}

pub(crate) fn plane_sel(s: &Session, pl: &PlaneRef) -> Option<Sel> {
    match pl {
        PlaneRef::Origin { name } => Some(Sel::Plane { name: name.clone(), feature: None }),
        PlaneRef::Construction { feature, .. } => s.doc.feature(feature.0).map(|f| Sel::Plane { name: f.name.clone(), feature: Some(f.id) }),
        PlaneRef::Custom { plane } => face_sel(s, plane.origin),
        // The point picked on the face: the plane's origin can lie off the face (#3567).
        PlaneRef::Face { at, .. } => face_sel(s, *at),
        PlaneRef::Flipped { base, .. } => plane_sel(s, base),
        PlaneRef::Sketch { sketch } => Some(Sel::Feature { id: sketch.0 }),
        _ => None,
    }
}

/// A saved fixed plane as a command takes it, placed by `frame` where the design shows it.
pub(crate) fn fixed_plane_value(frame: &solidcraft_engine::doc::Mat, plane: &cad_values::Plane) -> Value {
    json!({
        "origin": pt(solidcraft_engine::doc::apply_point(frame, plane.origin)),
        "x_dir": pt(solidcraft_engine::doc::apply_vector(frame, plane.x)),
        "y_dir": pt(solidcraft_engine::doc::apply_vector(frame, plane.y))
    })
}

/// Refill a plane input in the feature's authoring frame. A fixed plane is not a nearby face;
/// keep its explicit world geometry until a replacement pick clears the saved input.
fn refill_plane_input(s: &Session, d: &mut Dialog, component: u64, base: &PlaneRef, input_index: usize, extra_key: &str) {
    let pick = match base {
        PlaneRef::Custom { plane } => {
            d.extra.insert(extra_key.into(), fixed_plane_value(&feature_frame(s, component), plane));
            None
        }
        PlaneRef::Origin { name } => {
            // Saved names are local. Showing the owning occurrence's datum avoids presenting
            // that local plane as the design's origin when the component has moved.
            let path = if component == s.active_component {
                s.active_occurrence_path.clone().unwrap_or_else(|| s.doc.first_path(component))
            } else {
                s.doc.first_path(component)
            };
            d.extra.insert(extra_key.into(), json!(name));
            let item = match name.to_ascii_uppercase().as_str() {
                "TOP" => "XY",
                "FRONT" => "XZ",
                "RIGHT" => "YZ",
                _ => name,
            };
            Some(Sel::Plane { name: if path.is_empty() { name.clone() } else { solidcraft_engine::origins::key(&path, item) }, feature: None })
        }
        PlaneRef::Datum { datum } => {
            d.extra.insert(extra_key.into(), json!(datum.key()));
            Some(Sel::Plane { name: datum.key(), feature: None })
        }
        _ => plane_sel(s, base),
    };
    if let Some(input) = d.inputs.get_mut(input_index) {
        input.items = pick.into_iter().collect();
    }
}

fn refill_offset_base(s: &Session, d: &mut Dialog, component: u64, base: &PlaneRef) {
    refill_plane_input(s, d, component, base, 0, "base");
    // A face plane made before planes took the face's middle keeps its origin while the same
    // face stays picked (`centred: false`), so an edit leaves it, and what is on it, in place.
    if let PlaneRef::Face { centred: false, .. } = base
        && let Some(face) = d.inputs.first().and_then(|i| i.items.first())
        && let Ok(face) = serde_json::to_value(face)
    {
        d.extra.insert("keep_origin".into(), face);
    }
}

pub(crate) fn op_index(o: &Operation) -> usize {
    match o {
        Operation::NewBody => 0,
        Operation::Join => 1,
        Operation::Cut => 2,
        Operation::Intersect => 3,
    }
}

/// The origin axis a unit direction runs along (either way), if any.
fn world_axis(d: Vec3) -> Option<String> {
    [("X", Vec3::X), ("Y", Vec3::Y), ("Z", Vec3::Z)]
        .into_iter()
        .find(|(_, a)| d.cross(*a).len() < 1e-9 && d.dot(*a) > 0.0)
        .map(|(n, _)| n.to_string())
}

fn pt3(v: Vec3) -> Value {
    json!([v.x, v.y, v.z])
}

/// A cylinder (or cone, #24230) being edited that stands on a flat face (a base of numbers there,
/// square to it): placed there, so it can take reference edges of that face (#6380), with its own
/// picked again. Not the picks a selection made when the window opened.
fn stand_on_face(
    app: &SolveApp,
    d: &mut Dialog,
    f: &solidcraft_engine::doc::Feature,
    base: &solidcraft_engine::doc::PointExpr,
    axis: &solidcraft_engine::doc::DirExpr,
    references: &[solidcraft_engine::doc::HoleReference],
) {
    let s = &app.session;
    let [x, y, z] = base.clone().map(|c| c.parse::<f64>().ok());
    if let (Some(x), Some(y), Some(z)) = (x, y, z)
        && let Some(face @ Sel::Face { .. }) = face_sel(s, Vec3::new(x, y, z))
        && let Sel::Face { body, index, .. } = &face
        && let Some(now) = axis_now(s, &pt_expr(axis))
        && planar_face(s, body, *index)
            .is_some_and(|(_, n)| solidcraft_kernel::affine::distance_along([0.0; 3], [n.x, n.y, n.z], [now.x, now.y, now.z]) > 1.0 - 1e-9)
        && let Kind::Primitive { at, .. } = &mut d.kind
    {
        *at = Some((Vec3::new(x, y, z), Some(now)));
        if let Some(inp) = d.inputs.first_mut() {
            inp.items = vec![face];
        }
        crate::hole_refs::restore(s, d, references, &f.edge_names, app.preferences.length_decimals);
    }
}

/// The reference edges of cylinder (or cone) `id`, as OK sends them when the window didn't place it on its
/// face: each edge found by its name where it is now, as `hole_refs::restore` finds them (else
/// at its saved point), with its saved distance. `None` when it has none.
fn cylinder_references_now(s: &Session, id: u64) -> Option<Vec<Value>> {
    let f = s.doc.feature(id)?;
    let (FeatureKind::Cylinder { base, axis, references, .. } | FeatureKind::Cone { base, axis, references, .. }) = &f.kind else { return None };
    if references.is_empty() {
        return None;
    }
    let st = crate::open_meshing::session_world(s);
    let [x, y, z] = base.clone().map(|c| c.parse::<f64>().ok());
    // On a reference circle (#18047): the circle where it is now, with its saved offset.
    if let [r] = references.as_slice()
        && let Some(o) = &r.circle
    {
        let found = match (x, y, z, axis_now(s, &pt_expr(axis))) {
            (Some(x), Some(y), Some(z), Some(dir)) => {
                let name = f.edge_names.first().map(String::as_str);
                solidcraft_engine::doc::hole_reference::circle_frame(&st, Vec3::new(x, y, z), -dir, (r.edge.0, name), false).ok()
            }
            _ => None,
        };
        let now = found.and_then(|c| Some(crate::selection::polyline_mid(st.body(&c.body)?.mesh().edges.get(c.edge)?)));
        return Some(vec![json!({"circle": pt3(now.unwrap_or(r.edge.0)), "offset": [o.x.to_string(), o.y.to_string()]})]);
    }
    let edges: Vec<(Vec3, Option<&str>)> = references.iter().enumerate().map(|(k, r)| (r.edge.0, f.edge_names.get(k).map(String::as_str))).collect();
    let found = match (x, y, z, axis_now(s, &pt_expr(axis))) {
        (Some(x), Some(y), Some(z), Some(dir)) => {
            solidcraft_engine::doc::hole_reference::reference_frame(&st, Vec3::new(x, y, z), -dir, &edges, false).ok()
        }
        _ => None,
    };
    let now = |k: usize| {
        let f = found.as_ref()?;
        let mesh = st.body(&f.body)?.mesh();
        Some(crate::selection::polyline_mid(mesh.edges.get(*f.edges.get(k)?)?))
    };
    Some(references.iter().enumerate().map(|(k, r)| json!({"edge": pt3(now(k).unwrap_or(r.edge.0)), "distance": r.distance.to_string()})).collect())
}

/// The direction an axis saved as `[x, y, z]` of numbers or unitless expressions (#18822) has
/// with the parameters as they are now.
pub(crate) fn axis_now(s: &Session, axis: &Value) -> Option<Vec3> {
    let c = axis.as_array().filter(|a| a.len() == 3)?;
    let v = |i: usize| match c.get(i)? {
        Value::Number(n) => n.as_f64(),
        Value::String(e) => s.doc.eval(e, ValueKind::Unitless).ok(),
        _ => None,
    };
    solidcraft_engine::doc::unit_direction(Vec3::new(v(0)?, v(1)?, v(2)?))
}

/// A point of expressions: numbers as numbers, expressions as strings.
pub(crate) fn pt_expr(p: &solidcraft_engine::doc::PointExpr) -> Value {
    Value::Array(p.iter().map(|e| e.parse::<f64>().ok().filter(|x| x.is_finite()).map_or_else(|| json!(e), |x| json!(x))).collect())
}

/// The edge a saved Plane or Point Along Path reopens with picked: the edge the feature finds by
/// its saved reference, so it (and with Tangent chain on, its whole chain) lights up as when it
/// was picked (#26900). The saved reference in `extra["path"]` is still what is sent until
/// another edge is picked. A reference that finds no edge keeps an empty pick in its place.
/// The saved point is in the frame of the feature's `component`, and `st` is the model placed in
/// the world, as the handle reads it.
fn saved_path_pick(s: &Session, st: &solidcraft_engine::doc::ModelState, component: u64, at: Vec3, name: &Option<String>) -> Sel {
    let at = if component == 0 { at } else { solidcraft_engine::doc::apply_point(&feature_frame(s, component), at) };
    match solidcraft_engine::doc::construct::saved_edge(st, at, name) {
        Some((body, index)) => {
            let point = st.body(&body).and_then(|b| b.mesh().edges.get(index).map(|e| polyline_mid(e))).unwrap_or(at);
            Sel::Edge { body, index, point }
        }
        None => Sel::Edge { body: String::new(), index: 0, point: at },
    }
}

/// A dialog that edits an existing feature, filled from it. The timeline is rolled back to just
/// before the feature, so its references show on the geometry they refer to.
pub fn for_feature(app: &SolveApp, id: u64, marker: Option<usize>) -> Option<Dialog> {
    // The form is filled from the feature: nothing in it is the user's pick yet (#33362).
    let mut d = for_feature_filled(app, id, marker)?;
    d.profiles_picked_in.clear();
    d.default_material = app.session.doc.feature(id).map(|feature| default_material_of(app, feature)).unwrap_or_default();
    Some(d)
}

/// The profiles `feature`'s default picks (`drawn_material`, #33362) take, sorted, by sketch.
fn default_material_of(app: &SolveApp, feature: &solidcraft_engine::doc::Feature) -> std::collections::BTreeMap<u64, Vec<usize>> {
    let world = crate::open_meshing::session_world(&app.session);
    let mut out = std::collections::BTreeMap::new();
    for (sketch, sel) in feature.kind.profile_sels() {
        if *sel != ProfileSel::DrawnMaterial || out.contains_key(&sketch) {
            continue;
        }
        let Some(ss) = world.sketch(sketch) else { continue };
        let mut ss = ss.clone();
        if let FeatureKind::Revolve { axis, .. } = &feature.kind {
            solidcraft_engine::doc::revolve_axis_profiles(&mut ss, solidcraft_engine::doc::SketchId(sketch), axis);
        }
        let mut material = profile_indices(&ss, sel);
        material.sort_unstable();
        out.insert(sketch, material);
    }
    out
}

/// The profiles of `ss` (the sketch `sketch`, solved as the feature takes it) a default pick takes,
/// sorted: from the dialog's record when its editor opened, else worked out now.
fn default_material_in(d: &Dialog, sketch: u64, ss: &solidcraft_engine::doc::SolvedSketch) -> Vec<usize> {
    d.default_material.get(&sketch).cloned().unwrap_or_else(|| {
        let mut material = profile_indices(ss, &ProfileSel::DrawnMaterial);
        material.sort_unstable();
        material
    })
}

fn for_feature_filled(app: &SolveApp, id: u64, marker: Option<usize>) -> Option<Dialog> {
    let _refill = Refill::start();
    let s = &app.session;
    let mut f = s.doc.feature(id)?.clone();
    pattern_to_world(s, &mut f);
    // A reversed plane or axis (#30164) reopens as its method's own form, with Reverse ticked.
    let reverse = match &mut f.kind {
        FeatureKind::ConstructionPlane { plane } => {
            let defined = match plane.unreversed() {
                (defined, Some(_)) => Some(defined.clone()),
                (_, None) => None,
            };
            defined.map(|defined| *plane = defined).is_some()
        }
        FeatureKind::ConstructionAxis { reverse, .. } => std::mem::take(reverse),
        _ => false,
    };
    // A bare number a feature saved is millimetres, while one typed into a field (and sent by OK)
    // is in the design's unit. In a design whose unit has changed since the feature was made, every
    // saved bare length comes back with "mm" written, so an unchanged OK keeps its size whichever
    // field shows it.
    if crate::length_input::unit(&s.doc) != "mm" {
        for (_, value, kind) in f.kind.inputs_mut() {
            if kind == ValueKind::Length && solidcraft_engine::doc::expr::is_bare_number(value) {
                *value = format!("{} mm", value.trim()).into();
            }
        }
    }
    let st = crate::open_meshing::session_world(s);
    let start = |cmd: &str| Dialog::for_command(app, cmd);
    let mut d = match &f.kind {
        FeatureKind::Extrude { sketch, profiles, extent, operation, thin, .. } => {
            let mut d = start("solid.extrude")?;
            d.kind = Kind::Extrude {
                distance: extent.distance.to_string(),
                direction: match (extent.direction, &extent.distance2) {
                    (Direction::Negative, Some(_)) => TWO_SIDES_REVERSED,
                    (_, Some(_)) => TWO_SIDES,
                    (Direction::Positive, None) => 0,
                    (Direction::Negative, None) => 1,
                    (Direction::Symmetric, None) => 2,
                },
                operation: op_index(operation),
                auto_op: false,
                smart: crate::smart_extrude::Smart { manual_dir: true, auto_to_object: app.preferences.extrude_auto_to_object, ..Default::default() },
                distance2: extent.distance2.as_deref().map(str::to_string).unwrap_or_else(|| length_default(s, "10")),
                taper: extent.taper.as_deref().map(str::to_string).unwrap_or_else(|| "0°".into()),
                taper_present: extent.taper.is_some(),
                taper2: extent.taper2.as_deref().map(str::to_string).unwrap_or_default(),
                to_offset: extent.to_offset.as_deref().map(str::to_string).unwrap_or_default(),
                start: extent.start_offset.as_deref().map(str::to_string).unwrap_or_default(),
                offset_start: extent.start_offset.is_some(),
                symmetric_offset: extent.symmetric_offset,
                all: extent.through_all,
                all2: extent.through_all2,
                to_offset2: extent.to_offset2.as_deref().map(str::to_string).unwrap_or_default(),
                thin: thin.is_some(),
                wall: thin.as_ref().map_or_else(|| length_default(s, "2"), |t| t.thickness.to_string()),
                wall_side: thin.as_ref().map_or(0, |t| WALL_SIDES.iter().position(|w| ThinSide::parse(w) == Some(t.side)).unwrap_or(0)),
                wall2: thin.as_ref().and_then(|t| t.thickness2.as_deref().map(str::to_string)).unwrap_or_else(|| length_default(s, "1")),
            };
            d.extra.insert("convention".into(), json!(extent.convention));
            if extent.extend_to_face {
                d.extra.insert("extend_to_face".into(), json!(true));
            }
            if extent.to_next {
                d.extra.insert("to_next".into(), json!(true));
            }
            // Extent references belong to the extrude's authoring frame, including free
            // points. They are not body-local picks (a reference may be on another body).
            let frame = feature_frame(s, f.component);
            // A plane or construction point To / From Object shows as itself (#8527).
            let references = [
                (TO_OBJECT, extent.to, extent.to_ref.as_ref()),
                (FROM_OBJECT, extent.from, extent.from_ref.as_ref()),
                (TO_OBJECT2, extent.to2, None),
            ];
            for (label, point, reference) in references {
                if let Some(point) = point {
                    set_object(&mut d.inputs, &mut d.active, label, true);
                    if let Some(input) = d.inputs.iter_mut().find(|i| i.label == label) {
                        let pick = reference.and_then(|r| reference_pick(s, r));
                        input.items =
                            vec![pick.unwrap_or(Sel::Vertex { body: String::new(), point: solidcraft_engine::doc::apply_point(&frame, point.0) })];
                    }
                }
            }
            if let Some(thin) = thin.as_ref().filter(|thin| !thin.outline) {
                set_thin(&mut d.inputs, true);
                if let Some(inp) = d.inputs.first_mut() {
                    inp.items = thin.curves.iter().map(|id| crate::selection::curve_pick(id, sketch.0, s.active_sketch)).collect();
                }
            } else {
                // A wall along areas' outline reopens with the areas picked (#29484).
                if thin.is_some() {
                    set_thin(&mut d.inputs, true);
                }
                let items = st.sketch(sketch.0).map(|ss| profile_indices(ss, profiles)).unwrap_or_default();
                if let Some(inp) = d.inputs.first_mut() {
                    inp.items = items.into_iter().map(|index| Sel::Profile { sketch: sketch.0, index }).collect();
                }
            }
            d
        }
        FeatureKind::Revolve {
            sketch,
            profiles,
            axis,
            angle,
            operation,
            angle2,
            symmetric,
            convention,
            join_profile_arcs,
            join_profile_curves,
            to,
            to_ref,
            ..
        } => {
            let mut d = start("solid.revolve")?;
            let frame = feature_frame(s, f.component);
            let stored_axis = match axis {
                AxisRef::Line { origin, dir } => Some(line_axis_value(s, &frame, origin, dir.0)),
                // An edge or face that is gone stays the reference until another is picked.
                AxisRef::Model { geo } if model_axis_sel(s, geo).is_none() => serde_json::to_value(geo).ok(),
                _ => None,
            };
            d.kind = Kind::Revolve { angle: shown_expr(angle, ValueKind::Angle), operation: op_index(operation), axis: stored_axis };
            d.extra.insert("convention".into(), json!(convention));
            d.extra.insert("join_profile_arcs".into(), json!(join_profile_arcs));
            d.extra.insert("join_profile_curves".into(), json!(join_profile_curves));
            if let Some(a2) = angle2 {
                d.extra.insert("angle2".into(), json!(a2));
            }
            if *symmetric {
                d.extra.insert("direction".into(), json!("symmetric"));
            }
            if let Some(point) = to {
                set_to_object(&mut d.inputs, &mut d.active, true);
                if let Some(input) = d.inputs.iter_mut().find(|i| i.label == TO_OBJECT) {
                    // A plane or construction point To Object shows as itself (#8527).
                    let pick = to_ref.as_ref().and_then(|r| reference_pick(s, r));
                    let shown = solidcraft_engine::doc::apply_point(&frame, point.0);
                    // A reference the dialog cannot show (a planar face's plane, a fixed or script
                    // plane) shows at its point; OK unchanged sends a face as `face` and
                    // any other as its point, which the redefine matches to the stored reference.
                    if pick.is_none() {
                        let send = to_ref.as_ref().and_then(|r| kept_revolve_to(r, shown));
                        if let Some(send) = send {
                            d.extra.insert(REVOLVE_TO_FACE.into(), json!({"shown": pt(shown), "send": send}));
                        }
                    }
                    input.items = vec![pick.unwrap_or(Sel::Vertex { body: String::new(), point: shown })];
                }
            }
            let items = st
                .sketch(sketch.0)
                .map(|ss| {
                    let mut ss = ss.clone();
                    solidcraft_engine::doc::revolve_axis_profiles(&mut ss, *sketch, axis);
                    profile_indices(&ss, profiles)
                })
                .unwrap_or_default();
            if let Some(inp) = d.inputs.get_mut(0) {
                inp.items = items.into_iter().map(|index| Sel::Profile { sketch: sketch.0, index }).collect();
            }
            let ax = axis_reference_pick(s, axis, Some(sketch.0));
            if let Some(inp) = d.inputs.get_mut(1) {
                inp.items = ax.into_iter().collect();
            }
            d
        }
        FeatureKind::Fillet { edges, radius, body, .. } | FeatureKind::Chamfer { edges, distance: radius, body, .. } => {
            let edge_pick = |i: usize, p: Vec3| {
                blend_edge_refill(s, &f, body.as_deref(), edges, i)
                    .or_else(|| f.edge_names.get(i).and_then(|name| named_refill(s, body.as_deref(), name, p, true)))
                    .or_else(|| edge_sel(s, p))
            };
            let chamfer = matches!(f.kind, FeatureKind::Chamfer { .. });
            let mut d = start(if chamfer { "solid.chamfer" } else { "solid.fillet" })?;
            d.kind = fillet_kind(&shown_expr(radius, ValueKind::Length), chamfer);
            // The saved edges are the picks alone; whether their chains were rounded with them is
            // kept as saved (#15939).
            if let FeatureKind::Fillet { tangent_chain, .. } | FeatureKind::Chamfer { tangent_chain, .. } = &f.kind {
                d.extra.insert("tangent_chain".into(), json!(tangent_chain));
            }
            if let Kind::Fillet { chain, ctype, distance2, angle, flip, .. } = &mut d.kind {
                *chain = false;
                // An unequal chamfer: two distances, or a distance and an angle.
                if let FeatureKind::Chamfer { distance2: d2, angle: a, flip: f, .. } = &f.kind {
                    if let Some(v) = d2 {
                        *ctype = 1;
                        *distance2 = shown_expr(v, ValueKind::Length);
                    } else if let Some(v) = a {
                        *ctype = 2;
                        *angle = shown_expr(v, ValueKind::Angle);
                    }
                    *flip = *f;
                }
            }
            if let FeatureKind::Fillet { corner, .. } = &f.kind
                && !corner.is_rolling()
            {
                d.extra.insert("corner".into(), json!("g2"));
            }
            // the chamfer's own corner type, so editing it keeps it (Mitre, the default, is not sent)
            if let FeatureKind::Chamfer { corner, .. } = &f.kind
                && !corner.is_mitre()
            {
                d.extra.insert("corner".into(), json!(corner.word()));
            }
            // the fillet's own turn, so editing it keeps it: Auto, the dialog's default, is not sent
            if let FeatureKind::Fillet { turn, .. } = &f.kind {
                use solidcraft_engine::doc::FilletTurn;
                match turn {
                    // Auto is the default, so it is not sent.
                    FilletTurn::Auto => {
                        d.extra.remove("turn");
                    }
                    FilletTurn::Mitre => {
                        d.extra.insert("turn".into(), json!("mitre"));
                    }
                    FilletTurn::Swept => {
                        d.extra.insert("turn".into(), json!("swept"));
                    }
                }
            }
            // the fillet's own overflow, so editing it keeps it (a fillet saved before the option
            // rolls past, #30466)
            if let FeatureKind::Fillet { overflow, .. } = &f.kind {
                use solidcraft_engine::doc::FilletOverflow;
                let word = match overflow {
                    FilletOverflow::KeepEdges => "keep_edges",
                    FilletOverflow::RollPast => "roll_past",
                };
                d.extra.insert("overflow".into(), json!(word));
            }
            // A fillet that reduces or tapers a radius too large for its edges.
            if let FeatureKind::Fillet { fit, .. } = &f.kind {
                use solidcraft_engine::doc::FilletFit;
                let mode = match fit {
                    FilletFit::Exact => None,
                    FilletFit::Reduce => Some("reduce"),
                    FilletFit::Taper => Some("taper"),
                };
                if let Some(mode) = mode {
                    d.extra.insert("fit".into(), json!(mode));
                }
            }
            // Non-constant fillets restore their section and sizing controls.
            if let FeatureKind::Fillet { style, .. } = &f.kind {
                match style {
                    FilletStyle::Constant => {}
                    FilletStyle::Curvature => {
                        d.extra.insert("type".into(), json!("curvature"));
                    }
                    FilletStyle::Chord => {
                        d.extra.insert("type".into(), json!("chord"));
                    }
                    FilletStyle::TwoDistance { distance2: second, flip: swapped } => {
                        d.extra.insert("type".into(), json!("two_distance"));
                        if let Kind::Fillet { distance2, flip, .. } = &mut d.kind {
                            *distance2 = shown_expr(second, ValueKind::Length);
                            *flip = *swapped;
                        }
                    }
                    FilletStyle::Variable { start, .. } | FilletStyle::Spline { start, .. } => {
                        match style {
                            FilletStyle::Variable { radius2, mid, smooth, .. } => {
                                d.extra.insert("type".into(), json!("variable"));
                                d.extra.insert("radius2".into(), json!(radius2));
                                d.extra.insert("mid".into(), json!(mid.iter().map(|(t, r)| json!([t, r])).collect::<Vec<_>>()));
                                d.extra.insert("smooth".into(), json!(smooth));
                            }
                            FilletStyle::Spline { knots, radii, .. } => {
                                d.extra.insert("type".into(), json!("spline"));
                                d.extra.insert("knots".into(), json!(knots));
                                d.extra.insert("radii".into(), json!(radii));
                            }
                            FilletStyle::Constant | FilletStyle::Chord | FilletStyle::Curvature | FilletStyle::TwoDistance { .. } => {}
                        }
                        // The start was the first edge's last point: ends swapped.
                        let first_end = edges.first().and_then(|p| edge_pick(0, p.0)).and_then(|x| match x {
                            Sel::Edge { body, index, .. } => crate::open_meshing::session_world(s)
                                .body(&body)
                                .and_then(|b| b.mesh().edges.get(index).and_then(|e| e.last().copied())),
                            _ => None,
                        });
                        let swapped = first_end.is_some_and(|e| e.dist(start.0) < 1e-6);
                        d.extra.insert("swap_ends".into(), json!(swapped));
                    }
                }
            }
            // A saved edge that the feature itself no longer finds (an upstream edit removed it) is
            // not looked up by its point here: the nearest edge would stand in for it, at any
            // distance, and OK would round that one or be refused for all. It is listed apart, in
            // red, with its point, and the list opens to show it (#26245).
            let lost = solidcraft_engine::doc::lost_blend_picks(&s.doc, &s.model.state_before(f.id), &f).unwrap_or_default();
            d.missing_edges = lost.iter().filter_map(|i| edges.get(*i).map(|p| p.0)).collect();
            if !d.missing_edges.is_empty() {
                d.listed = Some(0);
            }
            if let Some(inp) = d.inputs.first_mut() {
                inp.items = edges.iter().enumerate().filter(|(i, _)| !lost.contains(i)).filter_map(|(i, p)| edge_pick(i, p.0)).collect();
                d.picked_edges = inp.items.clone();
            }
            // Radii of their own, one per edge (`edge_radii`, set by a command): kept with the point
            // of the pick each belongs to, for OK to send them in the picks' order.
            if let FeatureKind::Fillet { edge_radii, .. } = &f.kind
                && edge_radii.len() == edges.len()
                && !edge_radii.is_empty()
            {
                let kept = edges.iter().enumerate().zip(edge_radii).filter(|((i, _), _)| !lost.contains(i));
                let kept = kept.filter_map(|((i, p), r)| match edge_pick(i, p.0)? {
                    Sel::Edge { point, .. } => Some(json!([pt3(point), r.to_string()])),
                    _ => None,
                });
                d.extra
                    .insert(KEPT_EDGE_RADII.into(), json!({"radius": shown_expr(radius, ValueKind::Length), "edges": Value::Array(kept.collect())}));
            }
            // Setbacks: one distance at exactly the dialog's smooth-patch corners shows in Setback;
            // any other list (from the command) is kept as saved.
            if let FeatureKind::Fillet { setbacks, corner, .. } = &f.kind
                && let Some(first) = setbacks.first()
            {
                let corners = fillet_corners(s, sels(&d, 0));
                // The saved corners are in the body's own frame; the dialog's picks, and the command
                // it hands them to, are where the body is shown (a moved part's corners too).
                let frames = stored_frames(s);
                let shown_on = d.picked_edges.iter().find_map(|e| match e {
                    Sel::Edge { body, .. } => Some(body.clone()),
                    _ => None,
                });
                let shown = |p: Vec3| shown_on.as_deref().map_or(p, |b| stored_on(&frames, b, p));
                let uniform = setbacks.iter().all(|c| c.distance == first.distance);
                let at_corners =
                    corners.len() == setbacks.len() && setbacks.iter().all(|c| corners.iter().any(|v| v.dist(shown(c.vertex.0)) < VERTEX_TOLERANCE));
                match &mut d.kind {
                    Kind::Fillet { setback, .. } if !corner.is_rolling() && uniform && at_corners => *setback = Some(first.distance.to_string()),
                    _ => {
                        let saved = setbacks.iter().map(|c| json!({"vertex": pt3(shown(c.vertex.0)), "distance": c.distance.to_string()}));
                        d.extra.insert("setbacks".into(), Value::Array(saved.collect()));
                    }
                }
            }
            if let FeatureKind::Fillet { faces, .. } = &f.kind
                && let Some(input) = d.inputs.first_mut()
            {
                for (i, face) in faces.iter().enumerate() {
                    if let Some(sel) = f
                        .face_names
                        .get(i)
                        .and_then(|name| named_refill(s, body.as_deref(), name, face.0, false))
                        .or_else(|| face_sel_on(s, body.as_deref(), face.0))
                    {
                        d.picked_edges.push(sel.clone());
                        input.items.push(sel);
                    }
                }
            }
            d.chain_applied = false;
            d
        }
        FeatureKind::Shell { faces, direction, tangent_chain, body, .. } => {
            let mut d = start("solid.shell")?;
            d.kind = Kind::simple_restore(&f.kind)?;
            d.extra.insert("tangent_chain".into(), json!(tangent_chain));
            if !direction.is_empty() && direction != "inside" {
                d.extra.insert("direction".into(), json!(direction));
            }
            if let Some(inp) = d.inputs.first_mut() {
                // A closed hollow stores no faces and the body it hollows (#794).
                if faces.is_empty() {
                    if let Some(name) = body {
                        inp.items = vec![Sel::Body { name: name.to_string() }];
                    }
                } else {
                    inp.items = faces
                        .iter()
                        .enumerate()
                        .filter_map(|(i, p)| {
                            f.face_names.get(i).and_then(|name| named_refill(s, f.kind.face_body(), name, p.0, false)).or_else(|| face_sel(s, p.0))
                        })
                        .collect();
                }
            }
            d
        }
        FeatureKind::VertexChamfer { vertices, body, .. } => {
            let mut d = start("solid.vertex_chamfer")?;
            d.kind = Kind::simple_restore(&f.kind)?;
            if let Some(inp) = d.inputs.first_mut() {
                let body = body.as_ref().map(ToString::to_string).unwrap_or_default();
                // The corners are kept in the body's own frame; the window shows and sends them
                // where the body is placed (a moved component), as the edge and face picks are.
                // A corner kept without its body's name is on the body with a corner there, as
                // `edge_sel_on` finds an edge's.
                let st = crate::open_meshing::session_world(s);
                let frames = stored_frames(s);
                let world = |p: Vec3| {
                    let near = |b: &solidcraft_engine::doc::ModelBody| {
                        let q = stored_on(&frames, &b.name, p);
                        let d = b.mesh().edges.iter().flatten().map(|v| v.dist(q)).fold(f64::INFINITY, f64::min);
                        (d, q)
                    };
                    st.bodies
                        .iter()
                        .filter(|b| body.is_empty() || b.name == body || b.definition_name() == body)
                        .map(near)
                        .min_by(|a, b| a.0.total_cmp(&b.0))
                        .map_or(p, |(_, q)| q)
                };
                inp.items = vertices.iter().map(|p| Sel::Vertex { body: body.clone(), point: world(p.0) }).collect();
            }
            d
        }
        FeatureKind::Dome { face, .. } => {
            let mut d = start("solid.dome")?;
            d.kind = Kind::simple_restore(&f.kind)?;
            if let Some(inp) = d.inputs.get_mut(0) {
                inp.items = f
                    .face_names
                    .first()
                    .and_then(|name| named_refill(s, f.kind.face_body(), name, face.0, false))
                    .or_else(|| face_sel(s, face.0))
                    .into_iter()
                    .collect();
            }
            d
        }
        FeatureKind::PartingDraft { plane, angle, method, split, body, exclude, .. } => {
            let mut d = start("solid.parting_draft")?;
            d.kind = Kind::PartingDraft {
                angle: shown_expr(angle, ValueKind::Angle),
                enlarge: method.is_enlarge(),
                split: *split,
                pos_name: f.body_names.first().cloned().unwrap_or_default(),
                neg_name: f.body_names.get(1).cloned().unwrap_or_default(),
            };
            // An explicit plane (one given by its origin and axes) is kept as it was until another
            // plane is picked; it need not lie on a face.
            refill_plane_input(s, &mut d, f.component, plane, 0, "plane");
            if let (Some(inp), Some(name)) = (d.inputs.get_mut(1), body) {
                inp.items = vec![Sel::Body { name: name.0.clone() }];
            }
            // Keep undrafted: each face found again by its name, so a face an upstream edit moved
            // stays kept; by its point only when the name is gone.
            if let Some(inp) = d.inputs.get_mut(2) {
                inp.items = exclude
                    .iter()
                    .enumerate()
                    .filter_map(|(i, p)| {
                        f.face_names.get(i).and_then(|name| named_refill(s, f.kind.face_body(), name, p.0, false)).or_else(|| face_sel(s, p.0))
                    })
                    .collect();
            }
            d
        }
        FeatureKind::Draft { faces, neutral, pull, .. } => {
            let mut d = start("solid.draft")?;
            d.kind = Kind::simple_restore(&f.kind)?;
            if let Some(inp) = d.inputs.get_mut(0) {
                inp.items = faces
                    .iter()
                    .enumerate()
                    .filter_map(|(i, p)| {
                        f.face_names.get(i).and_then(|name| named_refill(s, f.kind.face_body(), name, p.0, false)).or_else(|| face_sel(s, p.0))
                    })
                    .collect();
            }
            if let PlaneRef::Custom { .. } = neutral {
                refill_plane_input(s, &mut d, f.component, neutral, 1, "neutral");
            } else if let Some(inp) = d.inputs.get_mut(1) {
                inp.items = plane_sel(s, neutral).into_iter().collect();
            }
            // The pull turns with the part, as the neutral plane does, and the command maps it
            // back from the world into the feature's component.
            d.extra.insert("pull".into(), pt3(solidcraft_engine::doc::apply_vector(&feature_frame(s, f.component), pull.0)));
            d
        }
        // The mounting hole of press-in hardware is edited in the Hardware window, which keeps the hardware.
        hole @ FeatureKind::Hole { hardware: Some(_), .. } => {
            let (kind, inputs, extra) = crate::dialogs_sheet::for_feature(app, hole)?;
            let mut d = Dialog::new(kind, inputs);
            d.extra = extra;
            d
        }
        FeatureKind::Hole {
            position,
            at,
            direction,
            diameter,
            depth,
            hole,
            points,
            thread,
            thread_depth,
            hand,
            modeled,
            ease_out,
            to,
            to_ref,
            references,
            from_position,
            position_in_component,
            // The Class row's; a size without one keeps it through an edit (`timeline.redefine`).
            thread_class,
            // Not a dialog option, and dropped by the edit: the edited hole's modelled thread is
            // made at the thread's size.
            face_as_drawn: _,
            // Not a dialog option; the edit keeps it (`timeline.redefine`).
            half_turn_flanks: _,
            // Not a dialog option; the edit keeps it (`timeline.redefine`).
            drilled_then_sized: _,
            old_surface_start: _,
            mirror_outward: _,
            measure_from: _,
            auto_thread_diameter,
            // An older design's drill, shown as the hole's own while its thread comes to the size
            // it was saved for, so OK keeps it (`timeline.redefine`).
            saved_drill_for,
            // A hole with hardware is edited in the Hardware window (above).
            hardware: _,
            far,
            // The bolt a clearance hole was sized for: it reopens as one (#17948).
            clearance,
        } => {
            let mut d = start("solid.hole")?;
            let free_start = *from_position || *position_in_component;
            let frame = if *position_in_component { feature_frame(s, f.component) } else { solidcraft_engine::doc::IDENTITY };
            if free_start {
                d.extra.insert("from_position".into(), json!(from_position));
            }
            let mut k = hole_defaults(s);
            if let Kind::Hole { diameter: dia, depth: dep, kind, cb_diameter, cb_depth, cs_diameter, cs_angle, opts } = &mut k {
                *dia = diameter.to_string();
                match far {
                    Some(solidcraft_engine::doc::HoleSeat::Counterbore { cb_diameter: a, cb_depth: b }) => {
                        opts.far = 1;
                        opts.far_diameter = a.to_string();
                        opts.far_depth = b.to_string();
                    }
                    Some(solidcraft_engine::doc::HoleSeat::Countersink { cs_diameter: a, cs_angle: b }) => {
                        opts.far = 2;
                        opts.far_diameter = a.to_string();
                        opts.far_angle = b.to_string();
                    }
                    None => {}
                }
                opts.all = depth.is_none();
                opts.angled = matches!(hole, HoleKind::Drilled { .. });
                opts.multiple = points.as_ref().is_some_and(|sp| !sp.single);
                if let Some(th) = thread {
                    opts.tapped = true;
                    opts.thread = th.clone();
                    opts.thread_class.clone_from(thread_class);
                    opts.hand = *hand;
                    opts.modeled = *modeled;
                    opts.ease_out = crate::dialogs_thread::Ease::of(ease_out);
                    // A drill left to a thread given as a text parameter or expression follows the
                    // size it comes to on rebuild; any other saved drill is the hole's own, even one
                    // equal to the thread service's drill for the size (an older design's d - P
                    // metric drill among them). So is an older design's drill while the thread
                    // comes to the size it was saved for (`saved_drill_for`): the field shows it and
                    // OK sends it, which the edit keeps; a new size takes its own drill.
                    let size_now = crate::dialogs_thread::tapped_size(&s.doc, th).ok().map(|t| t.designation);
                    if !auto_thread_diameter || (saved_drill_for.is_some() && *saved_drill_for == size_now) {
                        opts.drill = Some(diameter.to_string());
                    }
                }
                // A clearance hole reopens as one, with its bolt size and fit (#17948). Its
                // diameter is an override only when it isn't the table's for them, as when it was
                // made; a tapped hole is tapped whatever it was drilled to.
                // A record of a size or fit the window doesn't list (a hand-edited file, a later
                // build's) is left out: the hole reopens from its numbers, as before.
                let fit_of = |c: &solidcraft_engine::doc::HoleClearance| crate::dialogs_hole::CLEARANCE_FITS.iter().position(|fit| fit.1 == c.fit);
                let clearance = clearance
                    .as_ref()
                    .filter(|_| thread.is_none())
                    .filter(|c| fit_of(c).is_some() && solidcraft_engine::cmd::clearance_sizes().contains(&c.size));
                if let Some(c) = clearance {
                    opts.clearance = true;
                    opts.clearance_size.clone_from(&c.size);
                    opts.clearance_fit = fit_of(c).unwrap_or(crate::dialogs_hole::NORMAL_FIT);
                    // The table's diameter is a plain number equal to it; one that names
                    // parameters is the hole's own, and stays one.
                    let table = crate::dialogs_hole::clearance_table_diameter(opts);
                    let plain = solidcraft_engine::doc::expr::references(diameter.as_str()).is_empty();
                    let saved = s.doc.eval(diameter, ValueKind::Length).ok();
                    if !plain || !table.zip(saved).is_some_and(|(t, d)| (t - d).abs() <= 1e-9) {
                        opts.clearance_diameter = Some(diameter.to_string());
                    }
                }
                // The screw head the recess of Hole Type `kind` was sized to, by its place in
                // `SCREW_HEADS`; 0 (none) for a recess typed by hand.
                let head_of = |kind: usize| {
                    let head = clearance.and_then(|c| c.head.as_deref());
                    crate::dialogs_hole::SCREW_HEADS
                        .iter()
                        .position(|h| h.1.is_some_and(|standard| Some(standard) == head && crate::dialogs_hole::head_hole_kind(standard) == kind))
                        .unwrap_or(0)
                };
                opts.thread_full_depth = thread_depth.is_none();
                if let Some(depth) = thread_depth {
                    opts.thread_depth = depth.to_string();
                }
                if let Some(dd) = depth {
                    *dep = dd.to_string();
                }
                match hole {
                    HoleKind::Counterbore { cb_diameter: a, cb_depth: b, tip_angle, bridge } => {
                        *kind = 1;
                        // The head it was sized to, filled for its bolt size already: the saved
                        // counterbore shows as saved, and a new size or head fills it again. One
                        // typed by hand has none.
                        opts.head = head_of(1);
                        opts.head_filled = (opts.head != 0).then(|| (opts.head, opts.clearance_size.trim().to_string()));
                        opts.bridge = bridge.as_ref().map(ToString::to_string).unwrap_or_default();
                        *cb_diameter = a.to_string();
                        *cb_depth = b.to_string();
                        if let Some(angle) = tip_angle {
                            opts.angled = true;
                            opts.tip_angle = angle.to_string();
                        }
                    }
                    HoleKind::Countersink { cs_diameter: a, cs_angle: b, tip_angle, head_clearance } => {
                        *kind = 2;
                        // As a counterbore's head (above).
                        opts.head = head_of(2);
                        opts.head_filled = (opts.head != 0).then(|| (opts.head, opts.clearance_size.trim().to_string()));
                        *cs_diameter = a.to_string();
                        *cs_angle = b.to_string();
                        opts.head_clearance = head_clearance.as_ref().map(ToString::to_string).unwrap_or_default();
                        if let Some(angle) = tip_angle {
                            opts.angled = true;
                            opts.tip_angle = angle.to_string();
                        }
                    }
                    HoleKind::Drilled { tip_angle } => {
                        opts.tip_angle = tip_angle.to_string();
                    }
                    HoleKind::Simple => {}
                }
            }
            d.kind = k;
            match points {
                Some(sp) if sp.single => {
                    // A Single hole at a sketch point: picked on its face where the point is now.
                    let id = sp.ids.first().cloned().unwrap_or_default();
                    let st = crate::open_meshing::session_world(s);
                    let at =
                        st.sketch(sp.sketch.0).and_then(|ss| ss.sketch.point_by_ref(&id).map(|p| ss.plane.to_world(p.pos))).unwrap_or(position.0);
                    if let Some(inp) = d.inputs.first_mut() {
                        // Editing a Single hole places it at exactly one point: a pick replaces.
                        inp.multi = false;
                        inp.items = vec![face_sel(s, at).unwrap_or(Sel::Face { body: String::new(), index: 0, point: at })];
                    }
                    d.extra.insert("direction".into(), pt_expr(direction));
                    d.extra.insert("single_point".into(), json!({"point": pt3(at), "sketch": sp.sketch.0, "id": id}));
                }
                Some(sp) => {
                    d.inputs = multiple_hole_inputs();
                    // Points gone from the sketch are left out (#8087), so OK drops them.
                    let st = crate::open_meshing::session_world(s);
                    let kept = |id: &&String| st.sketch(sp.sketch.0).is_none_or(|ss| ss.sketch.point_by_ref(id).is_some());
                    if let Some(inp) = d.inputs.first_mut() {
                        inp.items = sp.ids.iter().filter(kept).map(|id| Sel::SketchPoint { id: format!("{}:{id}", sp.sketch) }).collect();
                    }
                    if sp.flip {
                        d.extra.insert("flip".into(), json!(true));
                    }
                }
                None => {
                    let original = solidcraft_engine::doc::apply_point(&frame, position.0);
                    let pick = if free_start {
                        Sel::Face { body: String::new(), index: 0, point: original }
                    } else {
                        // Evaluation projects the stored point onto the face along the drill
                        // direction when the body moves; seed the Face pick there too (#10689).
                        // Keep `position_exprs.point` as the stored value so expressions stay only
                        // when the pick is still that point (a moved face drops them for numbers).
                        let on_face = solidcraft_engine::doc::hole_start(
                            &crate::open_meshing::session_world(s),
                            &f,
                            position.0,
                            axis_now(s, &pt_expr(direction)).unwrap_or(-Vec3::Z),
                        );
                        face_sel(s, on_face).unwrap_or(Sel::Face { body: String::new(), index: 0, point: on_face })
                    };
                    if let Some(inp) = d.inputs.first_mut() {
                        // Editing a Single hole places it at exactly one point: a pick replaces.
                        inp.multi = false;
                        inp.items = vec![pick];
                    }
                    // A free position's direction is kept in the feature's component frame.
                    let mut direction = direction.clone();
                    if frame != solidcraft_engine::doc::IDENTITY {
                        solidcraft_engine::doc::map_dir_expr(&frame, &mut direction);
                    }
                    d.extra.insert("direction".into(), pt_expr(&direction));
                    // A position given as expressions (#1678) is sent again while the pick
                    // stays where the hole is; a new pick places it by the point picked.
                    if let Some(exprs) = at {
                        let mut exprs = exprs.clone();
                        if frame != solidcraft_engine::doc::IDENTITY {
                            solidcraft_engine::doc::map_point_expr(&frame, &mut exprs);
                        }
                        let exprs: Vec<&str> = exprs.iter().map(|e| e.as_str()).collect();
                        d.extra.insert("position_exprs".into(), json!({"at": exprs, "point": pt3(original)}));
                    }
                    crate::hole_refs::restore(s, &mut d, references, &f.edge_names, app.preferences.length_decimals);
                }
            }
            if let Some(to) = to {
                if let Kind::Hole { opts, .. } = &mut d.kind {
                    opts.all = false;
                }
                // A plane or construction point To Object shows as itself (#8527).
                if let Some(pick) = to_ref.as_ref().and_then(|r| reference_pick(s, r)) {
                    set_to_object(&mut d.inputs, &mut d.active, true);
                    if let Some(input) = d.inputs.iter_mut().find(|i| i.label == TO_OBJECT) {
                        input.items = vec![pick];
                    }
                } else if *position_in_component {
                    set_to_object(&mut d.inputs, &mut d.active, true);
                    if let Some(input) = d.inputs.iter_mut().find(|i| i.label == TO_OBJECT) {
                        let point = solidcraft_engine::doc::apply_point(&frame, to.0);
                        input.items = vec![Sel::Vertex { body: String::new(), point }];
                    }
                } else {
                    with_to_object(&mut d, s, Some(to.0));
                }
            }
            // A hole at every point of a sketch.
            if points.as_ref().is_some_and(|sp| sp.ids.is_empty()) {
                d.extra.insert("all_points".into(), json!(true));
            }
            // Restore participating bodies into Target Bodies (#25466). A wildcard `["*"]`
            // (every body) is kept in `extra` so an unchanged edit preserves it while picking
            // explicit bodies overrides it.
            if f.participants.iter().any(|b| b == "*") {
                d.extra.insert("participants".into(), json!(f.participants));
            } else if !f.participants.is_empty()
                && let Some(input) = d.inputs.iter_mut().find(|i| i.label == targets::TARGETS)
            {
                input.items = f.participants.iter().map(|name| Sel::Body { name: name.clone() }).collect();
            }
            d
        }
        FeatureKind::Box { corner, length, width, height, operation, centred, .. } => {
            let mut d = start("solid.box")?;
            d.kind = Kind::Primitive {
                cmd: "solid.box",
                fields: vec![("length", stored_length(s, length)), ("width", stored_length(s, width)), ("height", stored_length(s, height))],
                operation: op_index(operation),
                at: None,
                refs: Default::default(),
            };
            // A box placed by its centre is edited by that centre, so it stays centred (#14487).
            d.extra.insert(if *centred { "center" } else { "corner" }.into(), pt_expr(corner));
            d
        }
        FeatureKind::Wedge { corner, length, width, height, top_x_min, top_x_max, top_z_min, top_z_max, operation, .. } => {
            let mut d = start("solid.wedge")?;
            d.kind = Kind::Primitive {
                cmd: "solid.wedge",
                fields: vec![
                    ("length", stored_length(s, length)),
                    ("width", stored_length(s, width)),
                    ("height", stored_length(s, height)),
                    ("top_x_min", stored_length(s, top_x_min)),
                    ("top_x_max", stored_length(s, top_x_max)),
                    ("top_z_min", stored_length(s, top_z_min)),
                    ("top_z_max", stored_length(s, top_z_max)),
                ],
                operation: op_index(operation),
                at: None,
                refs: Default::default(),
            };
            d.extra.insert("corner".into(), pt_expr(corner));
            d
        }
        FeatureKind::Cylinder { base, axis, radius, height, operation, references } => {
            let mut d = start("solid.cylinder")?;
            d.kind = Kind::Primitive {
                cmd: "solid.cylinder",
                fields: vec![round_size(s, radius), ("height", stored_length(s, height))],
                operation: op_index(operation),
                at: None,
                refs: Default::default(),
            };
            d.extra.insert("base".into(), pt_expr(base));
            d.extra.insert("axis".into(), pt_expr(axis));
            d.inputs = crate::hole_refs::cylinder_inputs("solid.cylinder");
            stand_on_face(app, &mut d, &f, base, axis, references);
            d
        }
        FeatureKind::Sphere { center, radius, operation } => {
            let mut d = start("solid.sphere")?;
            d.kind = Kind::Primitive {
                cmd: "solid.sphere",
                fields: vec![round_size(s, radius)],
                operation: op_index(operation),
                at: None,
                refs: Default::default(),
            };
            d.extra.insert("center".into(), pt_expr(center));
            d
        }
        FeatureKind::Torus { center, major, minor, operation } => {
            let mut d = start("solid.torus")?;
            d.kind = Kind::Primitive {
                cmd: "solid.torus",
                fields: vec![("major", stored_length(s, major)), ("minor", stored_length(s, minor))],
                operation: op_index(operation),
                at: None,
                refs: Default::default(),
            };
            d.extra.insert("center".into(), pt_expr(center));
            d
        }
        FeatureKind::Coil {
            base,
            axis,
            axis_ref,
            reversed,
            sketch,
            profiles,
            diameter,
            pitch,
            turns,
            section_size,
            section,
            position,
            start_angle,
            clockwise,
            end_cut,
            operation,
            targets: _,
            target_features: _,
        } => {
            use solidcraft_engine::doc::construct::GeoRef;

            let mut d = start("solid.coil")?;
            // An edit starts from the saved Coil, including when the new dialog uses preselection.
            for input in &mut d.inputs {
                input.items.clear();
            }
            d.extra.clear();
            d.profile_selection_changed = false;
            d.kind = Kind::Primitive {
                cmd: "solid.coil",
                fields: vec![
                    ("diameter", diameter.as_ref().map(|e| stored_length(s, e)).unwrap_or_default()),
                    ("revolutions", turns.to_string()),
                    ("pitch", stored_length(s, pitch)),
                    ("section_size", section_size.as_ref().map(|e| stored_length(s, e)).unwrap_or_default()),
                ],
                operation: op_index(operation),
                at: None,
                refs: Default::default(),
            };
            if let Some(sketch) = sketch {
                let items = st.sketch(sketch.0).map(|ss| profile_indices(ss, profiles)).unwrap_or_default();
                if let Some(inp) = d.inputs.get_mut(0) {
                    inp.items = items.into_iter().map(|index| Sel::Profile { sketch: sketch.0, index }).collect();
                }
            }
            d.extra.insert("base".into(), pt_expr(base));
            d.extra.insert("axis".into(), pt_expr(axis));
            if let Some(reference) = axis_ref {
                let profile_sketch = sketch.map(|id| id.0);
                let pick = match reference {
                    AxisRef::Model { geo: geo @ GeoRef::PlacedEdge { .. } } => {
                        solidcraft_engine::doc::construct::placed_edge_pick(&s.placed_document(), &s.model.state(), geo)
                            .map(|(body, index, point)| Sel::Edge { body, index, point })
                    }
                    AxisRef::Model { geo: GeoRef::Edge { at, name: Some(name) } } => {
                        solidcraft_engine::doc::construct::named_edge_pick(&st, *at, name).map(|(body, index, point)| Sel::Edge {
                            body,
                            index,
                            point,
                        })
                    }
                    _ => axis_reference_pick(s, reference, profile_sketch),
                };
                let (axis, pick) = match (reference, pick) {
                    (AxisRef::SketchAxis { .. }, pick) => (serde_json::to_value(reference).ok()?, pick),
                    (AxisRef::SketchLine { curve, sketch }, pick) => {
                        // A deleted line leaves the field empty so a new pick can replace the saved reference.
                        let axis = match sketch {
                            Some(owner) => json!({"sketch": owner, "curve": curve}),
                            None => json!({"curve": curve}),
                        };
                        let pick = pick.filter(|pick| coil_axis_param(app, pick, profile_sketch).is_ok());
                        (axis, pick)
                    }
                    (AxisRef::Model { geo: geo @ (GeoRef::Edge { .. } | GeoRef::Face { .. } | GeoRef::PlacedEdge { .. }) }, pick) => {
                        (serde_json::to_value(geo).ok()?, pick)
                    }
                    (_, Some(pick)) => (coil_axis_param(app, &pick, profile_sketch).ok()?, Some(pick)),
                    (AxisRef::Line { origin, dir }, None) => (coil_line_axis_value(&feature_frame(s, f.component), origin, dir.0), None),
                    (AxisRef::Model { geo }, None) => (serde_json::to_value(geo).ok()?, None),
                    _ => return None,
                };
                if let Some(pick) = pick
                    && let Some(input) = d.inputs.get_mut(1)
                {
                    input.items = vec![pick];
                }
                d.extra.insert("axis".into(), axis);
            }
            if *reversed {
                d.extra.insert("reversed".into(), json!(true));
            }
            match section {
                solidcraft_engine::doc::CoilSection::Square => {
                    d.extra.insert("section".into(), json!("square"));
                }
                solidcraft_engine::doc::CoilSection::Triangle => {
                    d.extra.insert("section".into(), json!("triangle"));
                }
                solidcraft_engine::doc::CoilSection::Circular => {}
            }
            match position {
                ..0 => d.extra.insert("section_position".into(), json!("inside")),
                1.. => d.extra.insert("section_position".into(), json!("outside")),
                0 => None,
            };
            if let Some(a) = start_angle {
                d.extra.insert("start_angle".into(), json!(a.to_string()));
            }
            if *clockwise {
                d.extra.insert("clockwise".into(), json!(true));
            }
            if *end_cut == solidcraft_engine::doc::CoilEndCut::Square {
                d.extra.insert("end_cut".into(), json!("square"));
            }
            d
        }
        FeatureKind::Cone { base, axis, radius, top_radius, height, operation, references } => {
            let mut d = start("solid.cone")?;
            d.kind = Kind::Primitive {
                cmd: "solid.cone",
                fields: vec![
                    ("radius", stored_length(s, radius)),
                    ("top_radius", stored_length(s, top_radius)),
                    ("height", stored_length(s, height)),
                ],
                operation: op_index(operation),
                at: None,
                refs: Default::default(),
            };
            d.extra.insert("base".into(), pt_expr(base));
            d.extra.insert("axis".into(), pt_expr(axis));
            // Standing on a flat face, as a cylinder does (#24230).
            d.inputs = crate::hole_refs::cylinder_inputs("solid.cone");
            stand_on_face(app, &mut d, &f, base, axis, references);
            d
        }
        FeatureKind::BoundaryFill { tools, tool_features, planes, cells, operation, remove_tools } => {
            let mut d = start("solid.boundary_fill")?;
            // The cells again, ticked where a stored cell point lies in the same cell. Cells are
            // picked where the tools are shown; the feature keeps them in its component's frame.
            let before = solidcraft_engine::doc::world_state(&s.doc, &s.model.state_before(f.id)).unwrap_or_default();
            let mut items = body_and_feature_sels(tools, tool_features);
            // A component's origin plane is kept by its datum key, as Offset Plane refills it.
            items.extend(planes.iter().filter_map(|pl| match pl {
                PlaneRef::Datum { datum } => Some(Sel::Plane { name: datum.key(), feature: None }),
                other => plane_sel(s, other),
            }));
            let tool_names = resolve_sel_body_names(&s.doc, &before, &items);
            let fill_on = fill_planes(s, &items);
            let found = fill_cells(&before, &tool_names, &fill_on);
            // The stored points are in the first tool's frame.
            let placed = s.model.state_before(f.id);
            let first_tool = tools.first().map(|t| t.0.as_str()).or_else(|| {
                tool_features
                    .iter()
                    .filter(|id| s.doc.feature(id.0).is_some_and(|g| !g.suppressed))
                    .find_map(|id| placed.feature_body_names(id.0).into_iter().next())
            });
            let shown = first_tool.and_then(|t| placed.body(t)).and_then(|b| s.doc.body_frame_at(b, &[]).ok());
            let stored: Vec<Vec3> = cells.iter().map(|c| shown.map_or(c.0, |m| solidcraft_engine::doc::apply_point(&m, c.0))).collect();
            let filled: Vec<String> = fill_cells_holding(&before, &tool_names, &fill_on, &stored, &found);
            d.kind = Kind::BoundaryFill {
                operation: op_index(operation),
                cells: found.into_iter().map(|(p, l)| (p, l.clone(), filled.contains(&l))).collect(),
                of: items.clone(),
                at: Some(measured_design(s)),
            };
            if let Some(inp) = d.inputs.first_mut() {
                inp.items = items;
            }
            if *remove_tools {
                d.extra.insert("remove_tools".into(), json!(true));
            }
            d
        }
        FeatureKind::Combine {
            target,
            tools,
            tool_features,
            operation,
            keep_tools,
            offset,
            offset_edges,
            offset_faces,
            offset_radius,
            placement,
        } => {
            let mut d = start("solid.combine")?;
            d.kind = Kind::Combine {
                operation: op_index(operation).max(1),
                keep_tools: *keep_tools,
                offset: offset.as_ref().map_or_else(|| "0 mm".to_string(), |e| e.as_str().to_string()),
                round_edges: *offset_edges == solidcraft_engine::doc::OffsetEdges::Round,
                picked_faces: !offset_faces.is_empty(),
                radius: offset_radius.as_ref().map(|e| e.as_str().to_string()).unwrap_or_default(),
                // The tool's placement (#23542), sent back as it was saved.
                placement: Box::new(crate::dialogs_combine::PlacementForm::loaded(placement)),
            };
            if !offset_faces.is_empty() {
                let mut input = SelInput::new(COMBINE_OFFSET_FACES, FACES, true).follows_control();
                input.items = offset_faces.iter().filter_map(|p| face_sel(&app.session, p.0)).collect();
                d.inputs.push(input);
            }
            if let Some(inp) = d.inputs.get_mut(0) {
                inp.items = vec![Sel::Body { name: target.to_string() }];
            }
            if let Some(inp) = d.inputs.get_mut(1) {
                inp.items = body_and_feature_sels(tools, tool_features);
            }
            d
        }
        FeatureKind::FingerJoint { bodies, count, clearance, inverted, edge_offset } => {
            let mut d = Dialog::new(
                Kind::FingerJoint {
                    count: count.to_string(),
                    clearance: clearance.to_string(),
                    inverted: *inverted,
                    edge_offset: edge_offset.as_ref().map_or_else(|| length_default(s, "0"), |value| crate::length_input::stored(&s.doc, value)),
                },
                vec![SelInput::new("ui.finger_joint_bodies", BODIES, true)],
            );
            if let Some(input) = d.inputs.first_mut() {
                input.items = bodies.iter().map(|body| Sel::Body { name: body.to_string() }).collect();
            }
            d
        }
        FeatureKind::Mirror { features, plane, bodies, placements, combine } => {
            let mut d = start("solid.mirror")?;
            let ids: Vec<u64> = features.iter().map(|f| f.0).collect();
            // Replay references stay features, including features that created a body.
            let as_features = !features.is_empty();
            if let Some(inp) = d.inputs.get_mut(0) {
                if !as_features {
                    // Bodies, though the editor opened with this feature selected in the timeline (#8207).
                    inp.accept = BODIES;
                    inp.label = objects_label(inp.accept);
                }
                if !bodies.is_empty() {
                    // Each body as the placement it was mirrored at shows it (an instance by its world name).
                    let own = s.model.state();
                    let world = |k: usize, name: &str| match (placements.get(k), own.body(name)) {
                        (Some(path), Some(b)) => s.doc.world_body_name(&own, name, s.doc.model_body_component(b), path),
                        _ => name.to_string(),
                    };
                    inp.items = bodies.iter().enumerate().map(|(k, name)| Sel::Body { name: world(k, name) }).collect();
                } else if as_features {
                    inp.accept = selection::FEATURES;
                    inp.label = objects_label(inp.accept);
                    inp.items = ids.iter().map(|id| Sel::Feature { id: *id }).collect();
                } else {
                    inp.items = st.bodies.iter().filter(|b| ids.contains(&b.feature)).map(|b| Sel::Body { name: b.name.clone() }).collect();
                }
            }
            refill_plane_input(s, &mut d, f.component, plane, 1, "plane");
            // Body copies are a new body or joined to their source; a feature replay keeps its own operation.
            if !as_features {
                d.extra.insert("combine".into(), json!(combine));
            }
            d
        }
        FeatureKind::Pattern {
            features,
            pattern,
            bodies: copied,
            placements,
            components,
            seeds,
            join,
            body_name_template,
            body_name_start,
            faces,
            faces_body,
            ..
        } => {
            let ids: Vec<u64> = features.iter().map(|f| f.0).collect();
            let bodies: Vec<Sel> = if copied.is_empty() {
                st.bodies.iter().filter(|b| ids.contains(&b.feature)).map(|b| Sel::Body { name: b.name.clone() }).collect()
            } else {
                // Each body as the placement it was copied from shows it (an instance by its world
                // name), as a mirror's.
                let own = s.model.state();
                let world = |k: usize, name: &str| match (placements.get(k), own.body(name)) {
                    (Some(path), Some(b)) => s.doc.world_body_name(&own, name, s.doc.model_body_component(b), path),
                    _ => name.to_string(),
                };
                copied.iter().enumerate().map(|(k, name)| Sel::Body { name: world(k, name) }).collect()
            };
            // Each component as the placement the pattern copies it from.
            let component_sels: Vec<Sel> =
                components.iter().filter_map(|id| s.doc.pattern_seed(*id, seeds).map(|o| Sel::Occurrence { path: vec![o.id] })).collect();
            let mut d = match pattern {
                PatternKind::Rectangular {
                    dir1,
                    count1,
                    spacing1,
                    dir2,
                    count2,
                    spacing2,
                    reference1,
                    reference2,
                    alignment,
                    alignment2,
                    reversed,
                    reversed2,
                    distance1,
                    distance2,
                    extent1,
                    extent2,
                    copy_at_end1,
                    copy_at_end2,
                    skip,
                    skip_members,
                    spacing_list1,
                    spacing_list2,
                } => {
                    let mut d = start("solid.pattern.rectangular")?;
                    d.extra.insert("alignment".into(), json!(alignment));
                    d.extra.insert("alignment2".into(), json!(alignment2));
                    d.extra.insert("reversed".into(), json!(reversed));
                    d.extra.insert("reversed2".into(), json!(reversed2));
                    // A recalled distance type must not outlive the pattern being edited.
                    for (key, distance) in [("distance1", distance1), ("distance2", distance2)] {
                        d.extra.insert(key.into(), json!(distance.as_str()));
                    }
                    d.extra.insert("copy_at_end1".into(), json!(copy_at_end1));
                    d.extra.insert("copy_at_end2".into(), json!(copy_at_end2));
                    d.set_pattern_skipped(skip.clone(), skip_members.clone());
                    d.kind = Kind::PatternRect {
                        count: count1.to_string(),
                        spacing: if reference1.is_some() { length_default(s, "20") } else { spacing1.to_string() },
                        count2: count2.as_deref().map(str::to_string).unwrap_or_else(|| "1".into()),
                        spacing2: spacing2.as_deref().map(str::to_string).unwrap_or_else(|| length_default(s, "20")),
                        extent: extent1.as_deref().map(str::to_string).unwrap_or_else(|| length_default(s, "100")),
                        extent2: extent2.as_deref().map(str::to_string).unwrap_or_else(|| length_default(s, "100")),
                        list: if spacing_list1.is_empty() { default_spacing_list(s) } else { spacing_list_text(&s.doc, spacing_list1) },
                        list2: if spacing_list2.is_empty() { default_spacing_list(s) } else { spacing_list_text(&s.doc, spacing_list2) },
                    };
                    // Directions along the origin axes show as those axes; others are kept as is.
                    for (i, (key, dir)) in [("dir1", Some(*dir1)), ("dir2", *dir2)].into_iter().enumerate() {
                        let Some(dir) = dir else { continue };
                        match world_axis(dir.0) {
                            Some(name) => {
                                if let Some(inp) = d.inputs.get_mut(i + 1) {
                                    inp.items = vec![Sel::Axis { name, feature: None }];
                                }
                            }
                            None => {
                                d.extra.insert(key.into(), pt3(dir.0));
                            }
                        }
                    }
                    for (direction, reference) in [reference1, reference2].into_iter().enumerate() {
                        let Some(reference) = reference else { continue };
                        set_pattern_reference(&mut d, direction, true);
                        d.extra.insert(PATTERN_REFERENCES[direction].into(), serde_json::to_value(&reference.target).ok()?);
                        d.extra.insert(PATTERN_OFFSETS[direction].into(), json!(reference.offset.to_string()));
                        if let Some(input) = d.pattern_reference_input(direction).and_then(|index| d.inputs.get_mut(index)) {
                            input.items = saved_pick(s, &reference.target).into_iter().collect();
                        }
                    }
                    d.awaiting_pick = false;
                    d
                }
                PatternKind::Circular { origin, axis, count, angle, alignment, reversed, axis_ref, axis_feature, skip, skip_members } => {
                    let mut d = start("solid.pattern.circular")?;
                    d.extra.insert("alignment".into(), json!(alignment));
                    d.extra.insert("reversed".into(), json!(reversed));
                    d.set_pattern_skipped(skip.clone(), skip_members.clone());
                    d.kind = Kind::PatternCirc { count: count.to_string(), angle: angle.to_string() };
                    // The edge or face it turns about, else its construction axis, else an origin
                    // axis or its line. The line's origin goes back as stored: numbers, or the
                    // length expressions it follows (#10852).
                    let at_zero = origin.iter().all(|e| e.trim().parse::<f64>().is_ok_and(|v| v.abs() < 1e-9));
                    let origin: Vec<Value> =
                        origin.iter().map(|e| e.trim().parse::<f64>().map_or_else(|_| json!(e.to_string()), |v| json!(v))).collect();
                    use solidcraft_engine::doc::construct::GeoRef;
                    let pick = match (axis_ref, axis_feature) {
                        (Some(GeoRef::SketchCurve { sketch, curve }), _) => {
                            sketch_holds_curve(&crate::open_meshing::session_world(s), *sketch, curve)
                                .then(|| crate::selection::curve_pick(curve, *sketch, s.active_sketch))
                        }
                        (Some(GeoRef::Datum { datum }), _) => Some(Sel::Axis { name: datum.key(), feature: None }),
                        (Some(g), _) => model_axis_sel(s, g),
                        (None, Some(feature)) => construction_pick(s, feature.0, gone_axis),
                        (None, None) => world_axis(axis.0).filter(|_| at_zero).map(|name| Sel::Axis { name, feature: None }),
                    };
                    match (pick, axis_ref) {
                        (Some(pick), _) => {
                            if let Some(inp) = d.inputs.get_mut(1) {
                                inp.items = vec![pick];
                            }
                        }
                        // An edge or face that is gone stays the reference until another is picked.
                        (None, Some(g)) => {
                            d.extra.insert("axis".into(), serde_json::to_value(g).unwrap_or(Value::Null));
                        }
                        (None, None) => {
                            d.extra.insert("axis".into(), json!({"origin": origin, "dir": pt3(axis.0)}));
                        }
                    }
                    d
                }
                PatternKind::Path {
                    path_sketch,
                    path,
                    path_body,
                    path_edges,
                    count,
                    spacing,
                    extent,
                    flip,
                    orient,
                    start: at,
                    start_fraction,
                    skip,
                    skip_members,
                    straight_spacing,
                    ..
                } => {
                    let mut d = start("solid.pattern.path")?;
                    d.set_pattern_skipped(skip.clone(), skip_members.clone());
                    d.kind = Kind::PathPattern {
                        count: count.to_string(),
                        spacing: spacing.to_string(),
                        start: at.as_deref().map(str::to_string).unwrap_or_default(),
                        start_fraction: start_fraction.as_ref().map(ToString::to_string).unwrap_or_default(),
                        fraction: start_fraction.is_some(),
                    };
                    if let Some(inp) = d.inputs.get_mut(1) {
                        inp.items = path_sels(s, path_sketch, path, path_body, path_edges);
                    }
                    d.extra.insert("flip".into(), json!(flip));
                    d.extra.insert("orientation".into(), json!(if *orient { "path" } else { "identical" }));
                    d.extra.insert("spacing_measured".into(), json!(if *straight_spacing { "straight" } else { "along_path" }));
                    if *extent {
                        d.extra.insert("distance".into(), json!(spacing));
                    }
                    d
                }
            };
            // Join is kept as the pattern has it, not as last used (#21625).
            if matches!(pattern, PatternKind::Rectangular { .. } | PatternKind::Circular { .. }) {
                d.extra.insert("join".into(), json!(join));
            }
            if let Some(template) = body_name_template {
                d.extra.insert("body_name_template".into(), json!(template));
            }
            if let Some(start) = body_name_start {
                d.extra.insert("body_name_start".into(), json!(start));
            }
            d.pattern_skip_selecting = d.has_pattern_skips();
            // Replay references stay features, including features that created a body.
            let as_features = !features.is_empty();
            if let Some(inp) = d.inputs.first_mut() {
                if !faces.is_empty() {
                    inp.accept = FACES;
                    inp.label = objects_label(inp.accept);
                    let on = faces_body.as_ref().map(|b| b.0.as_str());
                    // The picks are in the frame of the body they were picked on, whichever component
                    // made the pattern, and the refill places them with that body. `pattern_to_world`
                    // moved them by the pattern's own component, so the saved ones are read.
                    let saved = match s.doc.feature(id).map(|saved| &saved.kind) {
                        Some(FeatureKind::Pattern { faces: saved, .. }) => saved.as_slice(),
                        _ => faces.as_slice(),
                    };
                    inp.items = body_face_sels(s, on, saved);
                } else if as_features {
                    inp.accept = selection::FEATURES;
                    inp.label = objects_label(inp.accept);
                    inp.items = ids.iter().map(|id| Sel::Feature { id: *id }).collect();
                } else if !component_sels.is_empty() {
                    // Same accept as Align of components: bodies/occurrences resolve to placements.
                    inp.accept = BODIES;
                    inp.label = "Components";
                    inp.items = component_sels;
                } else {
                    inp.accept = BODIES;
                    inp.label = objects_label(inp.accept);
                    inp.items = bodies;
                }
            }
            d
        }
        FeatureKind::Loft { sections, operation, rails, rail_fit, centerline, connectors, leave, continuity, .. } => {
            let mut d = start("solid.loft")?;
            let tangent = sections.iter().any(|sec| sec.point.is_some() && sec.tip == solidcraft_engine::doc::LoftTip::Tangent);
            d.kind = Kind::Loft {
                operation: op_index(operation),
                rail_fit: crate::dialogs_sweep::rail_fit_index(*rail_fit),
                rail_type: crate::dialogs_sweep::rail_type_index(centerline.is_some()),
                tip: usize::from(tangent),
                continuity: *continuity,
            };
            // A centerline is picked in the first rail row, as the rail type says.
            let picked = centerline.as_ref().map_or(rails.as_slice(), std::slice::from_ref);
            crate::dialogs_sweep::fill_rails(&mut d.inputs, 1, crate::dialogs_sweep::rail_sels(picked, s.active_sketch));
            crate::dialogs_sweep::grow_loft_rails(&mut d);
            if let Some(inp) = d.inputs.first_mut() {
                inp.items = sections
                    .iter()
                    .flat_map(|sec| {
                        if let Some(point) = &sec.point {
                            return vec![Sel::SketchPoint { id: format!("{}:{point}", sec.sketch.0) }];
                        }
                        let idx = st.sketch(sec.sketch.0).map(|ss| profile_indices(ss, &sec.profiles)).unwrap_or_default();
                        idx.into_iter().map(move |index| Sel::Profile { sketch: sec.sketch.0, index }).collect()
                    })
                    .collect();
            }
            crate::loft_handles::restore(&mut d.extra, connectors, leave);
            d
        }
        FeatureKind::Sweep {
            sketch,
            profiles,
            path_sketch,
            path,
            path_body,
            path_edges,
            operation,
            targets: _,
            target_features: _,
            orientation,
            twist,
            scale,
            rails,
            rail_fit,
            ..
        } => {
            let mut d = start("solid.sweep")?;
            let (opts, direction) = crate::dialogs_sweep::SweepOpts::of(orientation, twist, scale, *rail_fit, &feature_frame(s, f.component));
            d.kind = Kind::Sweep { operation: op_index(operation), opts };
            if let Some(inp) = d.inputs.get_mut(2) {
                inp.items = direction.into_iter().collect();
            }
            let mut sweep_rails = crate::dialogs_sweep::rail_sels(rails, s.active_sketch).into_iter();
            for inp in d.inputs.iter_mut().skip(3) {
                inp.items = sweep_rails.next().unwrap_or_default();
            }
            let items = st.sketch(sketch.0).map(|ss| profile_indices(ss, profiles)).unwrap_or_default();
            if let Some(inp) = d.inputs.get_mut(0) {
                inp.items = items.into_iter().map(|index| Sel::Profile { sketch: sketch.0, index }).collect();
            }
            if let Some(inp) = d.inputs.get_mut(1) {
                // The path is a chain of a body's edges or the curves of a sketch (#2216).
                // A body's edge is looked for on the body the path was picked on (#2216).
                inp.items = match path_body {
                    Some(body) => path_edges.iter().filter_map(|p| edge_sel_on(s, Some(body.0.as_str()), p.0)).collect(),
                    None => path
                        .iter()
                        .filter_map(|e| {
                            let (sketch, curve) = e.split(*path_sketch);
                            // A curve the sketch no longer holds is left out: the path must be
                            // picked again (#17550).
                            if !sketch_holds_curve(&st, sketch.0, curve) {
                                return None;
                            }
                            Some(crate::selection::curve_pick(curve, sketch.0, s.active_sketch))
                        })
                        .collect(),
                };
            }
            d
        }
        FeatureKind::ConstructionPlane { plane: PlaneRef::Offset { base, .. } } => {
            let mut d = start("construct.plane.offset")?;
            d.kind = Kind::simple_restore(&f.kind)?;
            refill_offset_base(s, &mut d, f.component, base);
            d
        }
        FeatureKind::ConstructionPlane { plane: PlaneRef::ThroughPoint { base, point } } => {
            let mut d = start("construct.plane.offset")?;
            refill_offset_base(s, &mut d, f.component, base);
            let frame = feature_frame(s, f.component);
            if let Some(inp) = d.inputs.get_mut(1) {
                // Face lookup during refill takes stored coordinates; the displayed point is world-space.
                inp.items = point_sel(s, point)
                    .into_iter()
                    .map(|mut pick| {
                        if let Sel::Vertex { point, .. } = &mut pick {
                            *point = solidcraft_engine::doc::apply_point(&frame, *point);
                        }
                        pick
                    })
                    .collect();
            }
            let mut world = f.kind.clone();
            world.transform_geometry(&frame);
            let FeatureKind::ConstructionPlane { plane: PlaneRef::ThroughPoint { point, .. } } = &world else { return None };
            if d.inputs.get(1).is_some_and(|input| !input.items.is_empty()) {
                d.extra.insert("through".into(), serde_json::to_value(point).ok()?);
            }
            d
        }
        FeatureKind::ConstructionPlane { plane: PlaneRef::AlongPath { path, t, chain, lie_along } } => {
            let mut d = start("construct.plane.along_path")?;
            let (item, sketch) = match path.as_ref() {
                solidcraft_engine::doc::construct::GeoRef::SketchCurve { sketch, curve } => {
                    (crate::selection::curve_pick(curve, *sketch, s.active_sketch), Some(*sketch))
                }
                solidcraft_engine::doc::construct::GeoRef::Edge { at, name } => {
                    // Preserve the saved named reference until a replacement is picked.
                    d.extra.insert("path".into(), json!({"type":"edge","at":pt3(*at),"name":name}));
                    (saved_path_pick(s, &st, f.component, *at, name), None)
                }
                _ => return None,
            };
            d.kind = Kind::PathPlane { t: t.to_string(), sketch, chain: *chain, lie_along: *lie_along };
            if let Some(input) = d.inputs.first_mut() {
                input.items = vec![item];
            }
            d
        }
        // Point along a path reopens with its path and position, like Plane along a path (#17154).
        FeatureKind::ConstructionPoint { def: solidcraft_engine::doc::construct::PointDef::AlongPath { path, t, chain } } => {
            let mut d = start("construct.point.along_path")?;
            let item = match path {
                solidcraft_engine::doc::construct::GeoRef::SketchCurve { sketch, curve } => {
                    crate::selection::curve_pick(curve, *sketch, s.active_sketch)
                }
                solidcraft_engine::doc::construct::GeoRef::Edge { at, name } => {
                    // Preserve the saved named reference until a replacement is picked.
                    d.extra.insert("path".into(), json!({"type":"edge","at":pt3(*at),"name":name}));
                    saved_path_pick(s, &st, f.component, *at, name)
                }
                _ => return None,
            };
            let Kind::Construct { t: position, chain: along_chain, .. } = &mut d.kind else { return None };
            *position = Some(t.to_string());
            *along_chain = Some(*chain);
            if let Some(input) = d.inputs.first_mut() {
                input.items = vec![item];
            }
            d
        }
        FeatureKind::ConstructionPlane {
            plane: PlaneRef::AxisPoint { .. } | PlaneRef::TwoEdges { .. } | PlaneRef::ThreePoints { .. } | PlaneRef::Perpendicular { .. },
        } => {
            let mut world = f.kind.clone();
            world.transform_geometry(&feature_frame(s, f.component));
            let FeatureKind::ConstructionPlane { plane } = &world else { return None };
            let (command, refs) = solidcraft_engine::cmd::picked_plane_refs(plane)?;
            let mut d = start(command)?;
            let keys = match &d.kind {
                Kind::Construct { keys, .. } => keys.clone(),
                _ => return None,
            };
            for (key, reference) in refs {
                // Keep the exact saved references when no new pick has replaced them. Fixed
                // points also need a visible pick to keep the shared form complete; a reference
                // that cannot be shown now leaves its row empty to pick again.
                let Some(input) = keys.iter().position(|k| *k == key).and_then(|i| d.inputs.get_mut(i)) else { continue };
                let (Some(pick), Ok(saved)) = (saved_pick(s, reference), serde_json::to_value(reference)) else { continue };
                input.items = vec![pick];
                d.extra.insert(key.into(), saved);
            }
            d
        }
        // Every axis is made of picks: its own form comes back with each one shown, and the exact
        // saved references are kept until a new pick replaces them (#28024).
        FeatureKind::ConstructionAxis { .. } => {
            let mut world = f.kind.clone();
            world.transform_geometry(&feature_frame(s, f.component));
            let FeatureKind::ConstructionAxis { def, .. } = &world else { return None };
            let (command, refs) = solidcraft_engine::cmd::picked_axis_refs(def);
            let mut d = start(command)?;
            // An edit starts from the saved axis, including when the new dialog uses preselection.
            for input in &mut d.inputs {
                input.items.clear();
            }
            let keys = match &d.kind {
                Kind::Construct { keys, .. } => keys.clone(),
                _ => return None,
            };
            for (key, reference) in refs {
                // The exact saved reference is the input's value until a new pick replaces it,
                // shown or not: a reference no chip can stand for (a component origin, a plane
                // with no face under it) still completes an unchanged edit.
                let Some(input) = keys.iter().position(|k| *k == key).and_then(|i| d.inputs.get_mut(i)) else { continue };
                let Ok(saved) = serde_json::to_value(reference) else { continue };
                // The reference here is in the world already, so the lookups must not place it
                // again (`stored_on` reads a refill's points as saved).
                let pick = {
                    let _world = WorldRefill::start();
                    saved_pick(s, reference)
                };
                if let Some(pick) = pick {
                    input.items = vec![pick];
                }
                d.extra.insert(key.into(), saved);
            }
            d
        }
        // The other points are made of picks too, and come back as the axes do. A point at the
        // average of points keeps its whole saved list until its picks change.
        FeatureKind::ConstructionPoint { .. } => {
            let mut world = f.kind.clone();
            world.transform_geometry(&feature_frame(s, f.component));
            let FeatureKind::ConstructionPoint { def } = &world else { return None };
            let (command, refs) = solidcraft_engine::cmd::picked_point_refs(def)?;
            let mut d = start(command)?;
            if let (Kind::Construct { other_side, .. }, solidcraft_engine::doc::construct::PointDef::EdgeAndPlane { other_side: saved, .. }) =
                (&mut d.kind, def)
            {
                *other_side = Some(*saved);
            }
            for input in &mut d.inputs {
                input.items.clear();
            }
            let keys = match &d.kind {
                Kind::Construct { keys, .. } => keys.clone(),
                _ => return None,
            };
            for (key, reference) in refs {
                let Some(input) = keys.iter().position(|k| *k == key).and_then(|i| d.inputs.get_mut(i)) else { continue };
                let Ok(saved) = serde_json::to_value(reference) else { continue };
                if input.multi {
                    // Each saved point shows as a row, a component's origin too, and keeps its
                    // reference with it (`saved_rows`).
                    let pick = {
                        let _world = WorldRefill::start();
                        point_pick(s, reference)
                    };
                    let Ok(shown) = serde_json::to_value(&pick) else { continue };
                    input.items.push(pick);
                    for (k, value) in [(key.to_string(), saved), (saved_rows_key(key), shown)] {
                        match d.extra.get_mut(&k) {
                            Some(Value::Array(list)) => list.push(value),
                            _ => {
                                d.extra.insert(k, Value::Array(vec![value]));
                            }
                        }
                    }
                    continue;
                }
                let pick = {
                    let _world = WorldRefill::start();
                    saved_pick(s, reference)
                };
                if let Some(pick) = pick {
                    input.items = vec![pick];
                }
                d.extra.insert(key.into(), saved);
            }
            d
        }
        FeatureKind::ConstructionPlane { plane: PlaneRef::Tangent { face, reference, .. } } => {
            let mut d = start("construct.plane.tangent")?;
            d.kind = Kind::simple_restore(&f.kind)?;
            if let Some(inp) = d.inputs.first_mut() {
                inp.items = geo_sel(s, face).into_iter().collect();
            }
            if let Some(inp) = d.inputs.get_mut(1) {
                inp.items = reference.as_deref().and_then(|r| geo_sel(s, r)).into_iter().collect();
            }
            // The saved point, placed in the world as the command reads it, is what is sent until
            // another is picked; its pick shows it. What is selected fills none in.
            if let Some(inp) = d.inputs.get_mut(2) {
                inp.items.clear();
            }
            let mut world = f.kind.clone();
            world.transform_geometry(&feature_frame(s, f.component));
            if let FeatureKind::ConstructionPlane { plane: PlaneRef::Tangent { point: Some(point), .. } } = &world
                && let Ok(saved) = serde_json::to_value(point)
                && let Some(inp) = d.inputs.get_mut(2)
            {
                let _world = WorldRefill::start();
                inp.items = vec![point_pick(s, point)];
                d.extra.insert("point".into(), saved);
            }
            d
        }
        FeatureKind::ConstructionPlane { plane: PlaneRef::Midplane { a, b, .. } } => {
            let mut d = start("construct.plane.midplane")?;
            if let Some(inp) = d.inputs.first_mut() {
                inp.items = geo_sel(s, a).into_iter().collect();
            }
            if let Some(inp) = d.inputs.get_mut(1) {
                inp.items = geo_sel(s, b).into_iter().collect();
            }
            d
        }
        FeatureKind::ConstructionPlane { plane: PlaneRef::AtAngle { base, axis_origin, axis_dir, line, direction_only, pivot, auto_base, .. } } => {
            let mut d = start("construct.plane.at_angle")?;
            d.kind = Kind::simple_restore(&f.kind)?;
            match &**base {
                _ if *auto_base => d.inputs[0].items.clear(),
                // A fixed plane ("Use fixed plane", #29494) stays as saved until another Plane is
                // picked: a face that happens to lie at its origin is not what it was made from.
                // It goes back in the component's own frame, as the axis below does: an edit reads
                // Plane at Angle's inputs there.
                // A selection the dialog opened with is not a new pick: it goes.
                PlaneRef::Custom { plane } => {
                    d.extra.insert("base".into(), json!({"origin": pt(plane.origin), "x_dir": pt(plane.x), "y_dir": pt(plane.y)}));
                    if let Some(inp) = d.inputs.first_mut() {
                        inp.items.clear();
                    }
                }
                _ => {
                    if let Some(inp) = d.inputs.first_mut() {
                        inp.items = plane_sel(s, base).into_iter().collect();
                    }
                }
            }
            // The line's origin goes back as stored: numbers, or the length expressions it follows.
            let at_zero = axis_origin.iter().all(|e| e.trim().parse::<f64>().is_ok_and(|v| v.abs() < 1e-9));
            let origin: Vec<Value> =
                axis_origin.iter().map(|e| e.trim().parse::<f64>().map_or_else(|_| json!(e.to_string()), |v| json!(v))).collect();
            use solidcraft_engine::doc::construct::GeoRef;
            let pick = match line.as_deref() {
                // A plane from one sketch line shows that line (#17274).
                Some(GeoRef::SketchCurve { sketch, curve }) => Some(crate::selection::curve_pick(curve, *sketch, s.active_sketch)),
                Some(GeoRef::Datum { datum }) => Some(Sel::Axis { name: datum.key(), feature: None }),
                Some(g) => saved_pick(s, g),
                None => world_axis(*axis_dir).filter(|_| at_zero).map(|name| Sel::Axis { name, feature: None }),
            };
            match (pick, line) {
                (Some(pick), _) => {
                    if let Some(inp) = d.inputs.get_mut(1) {
                        inp.items = vec![pick];
                    }
                }
                (None, Some(g)) => {
                    d.extra.insert("axis".into(), serde_json::to_value(g).unwrap_or(Value::Null));
                }
                (None, None) => {
                    d.extra.insert("axis".into(), json!({"origin": origin, "dir": pt3(*axis_dir)}));
                }
            }
            if *direction_only {
                const PIVOT: Accept = selection::VERTICES | selection::POINTS | selection::CONSTRUCTION_POINTS;
                set_object_accepting(&mut d.inputs, &mut d.active, "Pivot", PIVOT, true);
                if let Some(inp) = d.inputs.iter_mut().find(|i| i.label == "Pivot") {
                    inp.items = pivot.as_deref().and_then(|g| point_sel(s, g)).into_iter().collect();
                }
            }
            d
        }
        FeatureKind::Split { body, plane_trim: Some(trim), .. } => {
            let mut d = start("solid.split_body")?;
            if let Some(inp) = d.inputs.first_mut() {
                inp.items = vec![Sel::Body { name: body.to_string() }];
            }
            split_trim::restore(s, &mut d, trim);
            d
        }
        FeatureKind::Split {
            body,
            plane,
            tool,
            tool_plane,
            tool_sheet,
            tool_faces,
            tool_bodies,
            tool_body_features,
            sketch,
            line,
            curves,
            extend,
            ..
        } => {
            let mut d = start("solid.split_body")?;
            if let Some(inp) = d.inputs.first_mut() {
                inp.items = vec![Sel::Body { name: body.to_string() }];
            }
            // A chain saved without `line` (written by hand) shows its first curve as the tool.
            let first = line.as_ref().or(curves.first());
            if let (Some(k), Some(id)) = (sketch, first) {
                d.extra.insert("tool_sketch".into(), json!(k.0));
                let rest: Vec<&String> = curves.iter().filter(|c| *c != id).collect();
                if !rest.is_empty() || !extend {
                    d.extra.insert("tool_curves".into(), json!({"sketch": k.0, "line": id, "curves": rest, "extend": extend}));
                }
                if let Some(inp) = d.inputs.get_mut(1) {
                    inp.items = vec![crate::selection::curve_pick(id, k.0, s.active_sketch)];
                }
            } else if tool.is_none()
                && *tool_sheet == solidcraft_engine::doc::SplitSheet::Body
                && (!tool_body_features.is_empty() || !tool_bodies.is_empty())
            {
                d.kind = Kind::Split { sheet: 2, trim: false };
                let mut rest = Vec::new();
                if let Some((&first_feat, tail_feats)) = tool_body_features.split_first() {
                    if let Some(inp) = d.inputs.get_mut(1) {
                        inp.items = vec![Sel::Feature { id: first_feat.0 }];
                    }
                    rest = body_and_feature_sels(tool_bodies, tail_feats);
                } else if let Some((first_body, tail_bodies)) = tool_bodies.split_first() {
                    if let Some(inp) = d.inputs.get_mut(1) {
                        inp.items = vec![Sel::Body { name: first_body.to_string() }];
                    }
                    rest = tail_bodies.iter().map(|b| Sel::Body { name: b.to_string() }).collect();
                }
                if !rest.is_empty() {
                    let mut more = SelInput::new(SPLIT_TOOL_BODIES, selection::BODY_OR_FEATURE, true).follows_control();
                    more.items = rest;
                    d.inputs.push(more);
                }
            } else if let Some(inp) = d.inputs.get_mut(1) {
                inp.items = match tool {
                    Some(t) => {
                        let pick = match f.face_names.first().filter(|name| !name.is_empty()) {
                            Some(name) => named_refill_on_body(s, t.body.as_ref(), name, t.point.0),
                            None => face_sel_on(s, Some(t.body.as_ref()), t.point.0),
                        };
                        if let Some(Sel::Face { body, index, .. }) = &pick {
                            d.extra.insert("split_tool_mode".into(), json!({"body": body, "index": index, "plane": tool_plane}));
                        }
                        pick.into_iter().collect()
                    }
                    None => plane_sel(s, plane).into_iter().collect(),
                };
                if tool.is_none()
                    && let PlaneRef::Custom { plane } = plane
                    && let Some(Sel::Face { body, index, .. }) = inp.items.first()
                {
                    let frame = feature_frame(s, f.component);
                    d.extra.insert(
                        "split_tool_mode".into(),
                        json!({
                            "body": body, "index": index,
                            "fixed_plane": {
                                "origin": pt(solidcraft_engine::doc::apply_point(&frame, plane.origin)),
                                "x_dir": pt(solidcraft_engine::doc::apply_vector(&frame, plane.x)),
                                "y_dir": pt(solidcraft_engine::doc::apply_vector(&frame, plane.y))
                            }
                        }),
                    );
                }
            }
            // The picked faces or the whole surface body (#9305): the other faces follow the tool
            // face's name in the feature's face names.
            if let Some(t) = tool {
                let sheet = match tool_sheet {
                    solidcraft_engine::doc::SplitSheet::Extended => 0,
                    solidcraft_engine::doc::SplitSheet::Faces => 1,
                    solidcraft_engine::doc::SplitSheet::Body => 2,
                };
                d.kind = Kind::Split { sheet, trim: false };
                if sheet == 1 {
                    let mut more = SelInput::new(SPLIT_TOOL_FACES, FACES, true).follows_control();
                    more.items = tool_faces
                        .iter()
                        .enumerate()
                        .filter_map(|(i, p)| match f.face_names.get(i + 1).filter(|name| !name.is_empty()) {
                            Some(name) => named_refill_on_body(s, t.body.as_ref(), name, p.0),
                            None => face_sel_on(s, Some(t.body.as_ref()), p.0),
                        })
                        .collect();
                    d.inputs.push(more);
                }
                if sheet == 2 && (!tool_bodies.is_empty() || !tool_body_features.is_empty()) {
                    let mut more = SelInput::new(SPLIT_TOOL_BODIES, selection::BODY_OR_FEATURE, true).follows_control();
                    more.items = body_and_feature_sels(tool_bodies, tool_body_features);
                    d.inputs.push(more);
                }
            }
            d
        }
        FeatureKind::Scale { bodies, body_features, origin, about, .. } => {
            let mut d = start("solid.scale")?;
            d.kind = Kind::simple_restore(&f.kind)?;
            if let Some(inp) = d.inputs.first_mut() {
                inp.items = body_and_feature_sels(bodies, body_features);
            }
            // It keeps what it scales about: the bodies' centre, its reference, or a fixed point.
            match about {
                Some(solidcraft_engine::doc::ScaleAbout::Centre) => {
                    d.extra.insert("about".into(), json!("centre"));
                }
                Some(solidcraft_engine::doc::ScaleAbout::Pick { at }) => {
                    if let Ok(v) = serde_json::to_value(at) {
                        d.extra.insert("about".into(), v);
                    }
                }
                None => {
                    d.extra.insert("origin".into(), pt3(origin.0));
                }
            }
            d
        }
        FeatureKind::OffsetFace { faces, body, .. } => {
            let mut d = start("solid.offset_face")?;
            d.kind = Kind::simple_restore(&f.kind)?;
            if let Some(inp) = d.inputs.first_mut() {
                inp.items = body_face_sels(s, body.as_deref(), faces);
            }
            if let Some(b) = body {
                d.extra.insert("body".into(), json!(b));
            }
            d
        }
        FeatureKind::TransformFace { .. } => transform_face::reopen(s, &f)?,
        FeatureKind::Thread { .. } => {
            let mut d = start("solid.thread")?;
            crate::dialogs_thread::reopen(&mut d, s, &f);
            d.sync_thread(s);
            d
        }
        FeatureKind::ShaftSpline { .. } => {
            let mut d = start(crate::dialogs_shaft_spline::COMMAND)?;
            crate::dialogs_shaft_spline::reopen(&mut d, s, &f);
            d
        }
        FeatureKind::BoundingSolid { bodies, body_features, contents, margin, margins } => {
            let mut d = start("solid.bounding_solid")?;
            d.kind = Kind::simple_restore(&f.kind)?;
            // A margin for each side (set by a command), while the Margin field is left alone.
            if let Some(margins) = margins {
                let sides: Vec<&str> = margins.iter().map(|m| m.as_ref()).collect();
                d.extra.insert(KEPT_MARGINS.into(), json!({"margin": shown_expr(margin, ValueKind::Length), "margins": sides}));
            }
            if let Some(inp) = d.inputs.first_mut() {
                inp.items = body_and_feature_sels(bodies, body_features);
            }
            // A component's envelope stays one.
            if *contents {
                d.extra.insert("component".into(), json!(f.component));
            }
            d
        }
        FeatureKind::SolidSweep { tool, path_sketch, path, motion, axis, origin, .. } => {
            let mut d = start("solid.solid_sweep")?;
            d.kind = Kind::simple_restore(&f.kind)?;
            if world_axis_index(solid_sweep_motion_index(*motion), axis, origin) == SAVED_AXIS {
                d.extra.insert(SOLID_SWEEP_SAVED_AXIS.into(), json!({"axis": expr_triple_json(axis), "origin": expr_triple_json(origin)}));
            }
            if let Some(inp) = d.inputs.first_mut() {
                inp.items = vec![Sel::Body { name: tool.0.clone() }];
            }
            if let (Some(sketch), Some(inp)) = (path_sketch, d.inputs.get_mut(1)) {
                inp.items = path.iter().map(|id| crate::selection::curve_pick(id, sketch.0, s.active_sketch)).collect();
            }
            d
        }
        FeatureKind::Pipe { path_sketch, path, path_body, path_edges, .. } => {
            let mut d = start("solid.pipe")?;
            d.kind = Kind::simple_restore(&f.kind)?;
            if let Some(inp) = d.inputs.first_mut() {
                inp.items = path_sels(s, path_sketch, path, path_body, path_edges);
            }
            d
        }
        FeatureKind::Emboss { sketch, profiles, targets, target_features, face, .. } => {
            let mut d = start("solid.emboss")?;
            d.kind = Kind::simple_restore(&f.kind)?;
            let items = st.sketch(sketch.0).map(|ss| profile_indices(ss, profiles)).unwrap_or_default();
            if let Some(inp) = d.inputs.first_mut() {
                inp.items = items.into_iter().map(|index| Sel::Profile { sketch: sketch.0, index }).collect();
            }
            if !targets.is_empty() {
                d.extra.insert("targets".into(), json!(targets));
            }
            if !target_features.is_empty() {
                d.extra.insert("target_features".into(), json!(target_features));
            }
            if let Some(face) = face
                && let Some(input) = d.inputs.get_mut(1)
            {
                input.items = vec![emboss_face_sel(s, f.component, face, f.face_names.first()?)?];
            }
            d
        }
        FeatureKind::Rib { sketch, curves, thickness, depth, flip, web, normal, extend, symmetric, .. } => {
            let mut d = start(if *web { "solid.web" } else { "solid.rib" })?;
            d.kind = Kind::Rib {
                web: *web,
                thickness: shown_expr(thickness, ValueKind::Length),
                depth: depth.as_deref().map(|e| shown_expr(e, ValueKind::Length)).unwrap_or_default(),
                flip: *flip,
                normal: *normal,
                extend: *extend,
                symmetric: *symmetric,
            };
            if let Some(inp) = d.inputs.first_mut() {
                inp.items = curves.iter().map(|id| crate::selection::curve_pick(id, sketch.0, s.active_sketch)).collect();
            }
            d
        }
        FeatureKind::ReplaceFace { faces, target, body } => {
            let mut d = start("solid.replace_face")?;
            if let Some(inp) = d.inputs.first_mut() {
                inp.items = body_face_sels(s, body.as_deref(), faces);
            }
            if let PlaneRef::Custom { .. } = target {
                refill_plane_input(s, &mut d, f.component, target, 1, "target");
            } else if let Some(inp) = d.inputs.get_mut(1) {
                inp.items = plane_sel(s, target).into_iter().collect();
            }
            if let Some(b) = body {
                d.extra.insert("body".into(), json!(b));
            }
            d
        }
        FeatureKind::DeleteFace { faces, body, heal, .. } => {
            let mut d = start("face.delete")?;
            d.kind = Kind::DeleteFaces { heal: *heal };
            if let Some(inp) = d.inputs.first_mut() {
                inp.items = faces.iter().filter_map(|p| face_sel(s, p.0)).collect();
            }
            if let Some(b) = body {
                d.extra.insert("body".into(), json!(b));
            }
            d
        }
        FeatureKind::Remove { bodies, body_features } => {
            let mut d = start("solid.remove")?;
            if let Some(inp) = d.inputs.first_mut() {
                inp.items = body_and_feature_sels(bodies, body_features);
            }
            d
        }
        kind @ FeatureKind::Move { bodies, body_features, copy_frames, .. } => {
            let mut d = start("solid.move")?;
            // Move stores distances in the first body's frame, which can differ from the
            // feature's component. Refill the world distances that the command accepts.
            let st = s.model.state();
            let first_body = bodies.first().map(|b| b.0.as_str()).or_else(|| {
                body_features.iter().find_map(|fid| {
                    if s.doc.feature(fid.0).is_some_and(|f| f.suppressed) {
                        return None;
                    }
                    st.feature_body_names(fid.0).into_iter().next()
                })
            });
            let frame = copy_frames
                .first()
                .map(|m| solidcraft_engine::doc::mat_mul(&feature_frame(s, f.component), m))
                .or_else(|| {
                    first_body.and_then(|body| {
                        s.placed_document()
                            .body_frames_with_source(&st)
                            .into_iter()
                            .find(|(world, own, ..)| world == body || own == body)
                            .map(|(.., frame)| frame)
                    })
                })
                .unwrap_or_else(|| feature_frame(s, f.component));
            crate::dialogs_move::for_feature(&s.doc, &mut d, kind, &frame);
            d
        }
        FeatureKind::CapturePosition { moves, joints } => {
            let (kind, inputs, extra) = crate::dialogs_capture::for_feature(&s.doc, moves, joints)?;
            let mut d = Dialog::new(kind, inputs);
            d.extra = extra;
            d
        }
        other => {
            let (kind, inputs, extra) = crate::dialogs_sheet::for_feature(app, other)
                .or_else(|| crate::dialogs_plastic::for_feature(app, other))
                .or_else(|| crate::dialogs_frame::for_feature(app, &f))
                .or_else(|| crate::dialogs_end_cap::for_feature(app, other))
                .or_else(|| crate::dialogs_end_plate::for_feature(app, id, other))
                .or_else(|| crate::dialogs_dogbone::for_feature(app, &f))
                .or_else(|| crate::dialogs_tab_slot::for_feature(app, other))
                .or_else(|| crate::dialogs_cell_grid::for_feature(app, other))
                .or_else(|| crate::dialogs_living_hinge::for_feature(app, other))
                .or_else(|| crate::dialogs_rotate_member::for_feature(app, id, other))
                .or_else(|| crate::dialogs_frame::trim_for_feature(app, other))
                .or_else(|| crate::dialogs_gusset::for_feature(app, other, f.component, &feature_frame(s, f.component)))
                .or_else(|| crate::dialogs_frame_plate::for_feature(app, other, f.component, &feature_frame(s, f.component)))
                .or_else(|| crate::dialogs_surface::for_feature(app, other, &feature_frame(s, f.component), &f.face_names))?;
            let mut d = Dialog::new(kind, inputs);
            d.extra = extra;
            d
        }
    };
    // Join, Cut and Intersect show their stored target bodies so the picks can be edited.
    targets::seed_edit(&mut d, &f);
    crate::dialogs_new_component::seed_edit(app, &mut d, id);
    if crate::length_input::unit(&s.doc) != "mm" {
        for value in crate::length_input::fields(&s.doc, &mut d.kind) {
            *value = crate::length_input::stored(&s.doc, value);
        }
        crate::length_input::extra(&mut d.extra, |e| crate::length_input::stored(&s.doc, e));
    }
    if let FeatureKind::Extrude { sketch, .. } = &f.kind
        && let Some(FeatureKind::Sketch { plane, .. }) = s.doc.feature(sketch.0).map(|f| &f.kind)
    {
        let mut plane = plane;
        // Plane nesting comes from design files: bound the walk just like other reference walks.
        for _ in 0..64 {
            match plane {
                PlaneRef::Offset { base, .. } | PlaneRef::AtAngle { base, .. } | PlaneRef::Flipped { base, .. } => plane = base,
                PlaneRef::Face { anchor: Some(anchor), .. } => {
                    let model = s.model.state();
                    if let Some(body) = model.body(&anchor.target.body) {
                        let owner = s.doc.model_body_component(body);
                        let name = s.doc.world_body_name(&model, &body.name, owner, &anchor.path);
                        if st.body(&name).is_some() && (!s.body_visible(&name) || s.display_opacity(&name) <= 0.0) {
                            d.edit_source_bodies.push(name);
                        }
                    }
                    break;
                }
                _ => break,
            }
        }
    }
    d.legacy_closed_sheet = legacy_closed_sheet(app, &f);
    // The name the feature gave its body, if it gave one: shown in Body Name, kept on OK. A cut
    // names the material it keeps there (#29393), never a piece it split a body into.
    let names = if solidcraft_engine::doc::keeps_removed_material(&f.kind) { &f.kept_names } else { &f.body_names };
    if body_name_slot(&d.kind).is_some()
        && let Some(name) = names.first().filter(|name| !name.trim().is_empty())
    {
        d.extra.insert("body_name".into(), json!(name));
    }
    // A cut that keeps the material it removes shows Keep Removed Material ticked (#29393).
    if f.keep_removed {
        d.extra.insert("keep_removed".into(), json!(true));
    }
    // Every feature with an edit dialog can be named there (#16088). Extrude's
    // existing Name row also works when creating the feature.
    let key = if matches!(f.kind, FeatureKind::Extrude { .. }) { "name" } else { "feature_edit_name" };
    d.extra.insert(key.into(), json!(f.name));
    d.editing = Some((id, marker));
    d.active = 0;
    d.error = None;
    d.reverse = reverse;
    // A construction plane, axis or point: its tool's Type row (#30164).
    auto::for_edit(&mut d);
    Some(d)
}

/// Whether `f` is a surface feature saved before `stays_surface` (#21969) whose result closed
/// and so is a solid: Surface Revolve, Sweep, Loft, Offset or Ruled Surface making a body whose
/// shells all close, or Extend closing the body it extends. Read from the model as it was before
/// the edit opened.
pub(crate) fn legacy_closed_sheet(app: &SolveApp, f: &solidcraft_engine::doc::Feature) -> bool {
    let extended = match &f.kind {
        FeatureKind::SurfaceRevolve { stays_surface: false, .. }
        | FeatureKind::SurfaceSweep { stays_surface: false, .. }
        | FeatureKind::SurfaceLoft { stays_surface: false, .. }
        | FeatureKind::SurfaceOffset { stays_surface: false, .. }
        | FeatureKind::SurfaceRuled { stays_surface: false, .. } => None,
        FeatureKind::SurfaceExtend { stays_surface: false, body, .. } => Some(body.0.as_str()),
        _ => return false,
    };
    let session = app.editing_state.as_ref().map_or(&app.session, |e| &e.original);
    let st = crate::open_meshing::session_world(session);
    match extended {
        Some(name) => st.body(name).is_some_and(|b| !b.body.is_mesh() && b.is_closed()),
        None => st.bodies.iter().any(|b| b.feature == f.id && !b.body.is_mesh() && b.is_closed()),
    }
}

#[cfg(test)]
mod param_refusal_tests {
    use super::*;
    use solidcraft_engine::Session;

    #[test]
    fn scale_strokes_accepts_the_range_shown_by_the_dialog() {
        let app = SolveApp::new(Session::default(), Default::default());
        assert_eq!(ink_scale_factor(&app, "0.01"), Ok(0.01));
        assert_eq!(ink_scale_factor(&app, "100"), Ok(100.0));
        assert_eq!(ink_scale_factor(&app, "101"), Err(tr!("sketch.brush_3d.scale_range")));
    }

    #[test]
    fn a_refused_parameter_change_shows_why() {
        // A triangle whose sides are parameters: a side longer than the other two together
        // has no solution, so the change is refused and the table shows the reason.
        let mut s = solidcraft_engine_app::session();
        s.execute("sketch.create", &json!({"plane": "XY", "name": "Tri"})).unwrap();
        s.execute("sketch.line", &json!({"points": [[0, 0], [40, 0], [20, 30]], "closed": true})).unwrap();
        for l in ["l1", "l2", "l3"] {
            s.execute("sketch.dimension", &json!({"entities": [l]})).unwrap();
        }
        s.execute("sketch.finish", &json!({})).unwrap();
        let name = s.doc.params.iter().find(|p| p.model).map(|p| p.name.clone()).unwrap();
        let before = s.doc.param(&name).map(|p| p.expr.clone());
        let mut app = SolveApp::new(s, Default::default());
        let why = app.run("parameters.change", json!({"name":name,"expression":"500 mm"})).unwrap_err();
        assert!(why.contains("Tri") && why.contains("conflict"), "{why}");
        assert_eq!(app.session.doc.param(&name).map(|p| p.expr.clone()), before);
        assert!(app.status.as_ref().is_some_and(|(m, _, error)| *error && m.contains("Tri")), "{:?}", app.status);
        assert!(app.run("parameters.change", json!({"name":name,"expression":"41 mm"})).is_ok());
    }
}

#[cfg(test)]
mod refused_ok_tests {
    //! A refused OK's error lasts only as long as the inputs it was about (#641).
    use cad_geom::det::DetMath;

    use super::*;
    use crate::scenario::Harness;

    fn steps(h: &mut Harness, steps: &[Value]) {
        for s in steps {
            h.step(s).unwrap();
        }
    }

    fn corner_join_app(mut session: Session) -> SolveApp {
        for (command, params) in [
            ("sketch.create", json!({"plane": "XY", "name": "Base"})),
            ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})),
            ("sketch.finish", json!({})),
            ("sheet.flange", json!({"sketch": "Base"})),
            ("sheet.flange", json!({"edges": [[50, 0, 0], [100, 30, 0]], "height": 20})),
        ] {
            session.execute(command, &params).unwrap();
        }
        SolveApp::new(session, Default::default())
    }

    fn corner_join_face_hits(app: &SolveApp) -> [(usize, Vec3); 2] {
        let state = app.session.model.state();
        let sheet = &state.surface_sheets[0];
        let body = state.body(&sheet.body).unwrap();
        let faces = body.body.faces(0.01).unwrap();
        [0, 1].map(|joint| {
            let source = sheet.bend_source_edge(joint, body).unwrap();
            sheet
                .bend_face_indices(body, &source)
                .into_iter()
                .find_map(|index| {
                    let point = faces.get(index)?.centroid;
                    body.body.faces_within(point, 1e-6).unwrap().iter().any(|&(face, _)| face == index).then_some((index, point))
                })
                .expect("a built flange has a point inside one of its faces")
        })
    }

    #[test]
    fn corner_join_dialog_sends_named_sources_not_viewport_picks() {
        let mut app = corner_join_app(solidcraft_engine_app::session());
        let body = app.session.model.state().surface_sheets[0].body.to_string();
        let mut dialog = Dialog::for_command(&app, "sheet.corner_join").unwrap();
        assert_eq!(dialog.command(), Some("sheet.corner_join"));
        assert!(preview_commands(&app, &dialog).is_err());
        for (input, (index, point)) in dialog.inputs.iter_mut().zip(corner_join_face_hits(&app)) {
            input.items = vec![Sel::Face { body: body.clone(), index, point }];
        }
        for (mode, overlap, expected) in [(0, "", "butt"), (1, "1 mm", "partial_overlap"), (1, "", "full_overlap")] {
            if let Kind::Sheet(crate::dialogs_sheet::Sm::CornerJoin { kind, overlap: value, .. }) = &mut dialog.kind {
                *kind = mode;
                *value = overlap.into();
            }
            let commands = preview_commands(&app, &dialog).unwrap();
            let (command, params) = &commands[0];
            assert_eq!(command, "sheet.corner_join");
            assert_eq!(params["kind"], expected);
            for key in ["covering", "covered"] {
                assert!(params[key].as_str().unwrap().contains('|'));
            }
            assert_eq!(params.get("overlap").is_some(), !overlap.is_empty());
            assert!(params.get("points").is_none());
            let reply = app.session.execute(command, params).unwrap();
            let reopened = for_feature(&app, reply["feature"].as_u64().unwrap(), None).unwrap();
            assert_eq!(reopened.command(), Some("sheet.corner_join"));
            assert!(reopened.inputs.is_empty());
            let before_edit = serde_json::to_value(&app.session.doc).unwrap();
            let reopened_commands = preview_commands(&app, &reopened).unwrap();
            assert_eq!(serde_json::to_value(&app.session.doc).unwrap(), before_edit, "preview must not edit the design");
            let (edit_command, edit) = &reopened_commands[0];
            assert_eq!(edit_command, "timeline.redefine");
            assert_eq!(edit["feature"], reply["feature"]);
            assert_eq!(edit["command"], "sheet.corner_join");
            for key in ["body", "covering", "covered", "kind", "overlap", "gap"] {
                assert_eq!(edit["params"].get(key), params.get(key), "reopened {key} in {expected}");
            }
            let feature = reply["feature"].as_u64().unwrap();
            let feature_kind = &app.session.doc.feature(feature).unwrap().kind;
            assert_eq!(crate::workspace::feature_icon(feature_kind), Some("corner_join"));
            assert_eq!(crate::timeline::icon_of(feature_kind), "corner_join");
            let before_kind = serde_json::to_value(feature_kind).unwrap();
            app.session.execute(edit_command, edit).unwrap();
            assert_eq!(serde_json::to_value(&app.session.doc.feature(feature).unwrap().kind).unwrap(), before_kind);
        }
    }

    #[test]
    fn corner_join_dialog_uses_definition_names_for_rotated_component_picks() {
        for (translate, axis, angle) in [([140, -25, 35], [0, 0, 1], "90 deg"), ([-80, 45, 12], [1, 0, 0], "37 deg")] {
            let mut session = solidcraft_engine_app::session();
            let component = session.execute("component.create", &json!({"name": "Part", "grounded": false})).unwrap();
            let occurrence = component["occurrence"].as_u64().unwrap();
            let mut app = corner_join_app(session);
            app.session.execute("occurrence.move", &json!({"occurrence": occurrence, "translate": translate, "axis": axis, "angle": angle})).unwrap();
            let local_hits = corner_join_face_hits(&app);
            let state = app.session.model.state();
            let sheet = &state.surface_sheets[0];
            let definition = sheet.body.clone();
            let local_points = local_hits.map(|(_, point)| point);
            let definition_body = state.bodies.iter().find(|body| body.name == definition).unwrap();
            let joints = sheet.corner_joints_at(&definition_body.body, local_points, 1e-6).unwrap();
            let sources = joints.map(|joint| sheet.bend_source_edge(joint, definition_body).unwrap().to_string());
            let world = crate::open_meshing::session_world(&app.session);
            let body = world.bodies.iter().find(|body| body.source_name.as_deref() == Some(definition.as_str())).unwrap();
            let points = local_points.map(|point| solidcraft_engine::doc::apply_point(&body.source_transform, point));
            assert_ne!(points, local_points, "the selection must use transformed world points");
            for order in [[0, 1], [1, 0]] {
                let mut dialog = Dialog::for_command(&app, "sheet.corner_join").unwrap();
                for (input, source) in dialog.inputs.iter_mut().zip(order) {
                    input.items = vec![Sel::Face { body: body.name.clone(), index: local_hits[source].0, point: points[source] }];
                }
                for (mode, overlap, expected_kind) in [(0, "", "butt"), (1, "1 mm", "partial_overlap"), (1, "", "full_overlap")] {
                    let Kind::Sheet(crate::dialogs_sheet::Sm::CornerJoin { kind, overlap: value, .. }) = &mut dialog.kind else {
                        panic!("the command has a corner form")
                    };
                    *kind = mode;
                    *value = overlap.into();
                    let before = serde_json::to_value(&app.session.doc).unwrap();
                    let commands = preview_commands(&app, &dialog).unwrap();
                    assert_eq!(serde_json::to_value(&app.session.doc).unwrap(), before);
                    let (command, params) = &commands[0];
                    assert_eq!(command, "sheet.corner_join");
                    assert_eq!(params["body"], definition);
                    assert_eq!(params["covering"], sources[order[0]]);
                    assert_eq!(params["covered"], sources[order[1]]);
                    assert_eq!(params["kind"], expected_kind);
                    assert_eq!(params.get("overlap").is_some(), !overlap.is_empty());
                    assert!(params.get("points").is_none());
                    app.session.execute(command, params).unwrap();
                }
            }
        }
    }

    #[test]
    fn corner_join_dialog_refills_expressions_and_swaps_named_sources_without_picks() {
        let app = corner_join_app(solidcraft_engine_app::session());
        let state = app.session.model.state();
        let sheet = &state.surface_sheets[0];
        let body = state.body(&sheet.body).unwrap();
        let covering = sheet.bend_source_edge(0, body).unwrap();
        let covered = sheet.bend_source_edge(1, body).unwrap();
        let feature: FeatureKind = serde_json::from_value(json!({
            "type": "sheet_corner_join", "body": sheet.body,
            "covering": covering, "covered": covered,
            "kind": "partial_overlap", "overlap": "corner_overlap", "gap": "corner_gap",
        }))
        .unwrap();
        let (mut form, mut inputs, extra) = crate::dialogs_sheet::for_feature(&app, &feature).unwrap();
        assert!(inputs.is_empty(), "saved identities never need reconstructed viewport picks");
        let Kind::Sheet(form) = &mut form else { panic!("the feature has a sheet form") };
        let commands = crate::dialogs_sheet::commands(&app, form, &inputs, &extra).unwrap();
        let params = &commands[0].1;
        assert_eq!(params["covering"], covering.to_string());
        assert_eq!(params["covered"], covered.to_string());
        assert_eq!(params["overlap"], "corner_overlap");
        assert_eq!(params["gap"], "corner_gap");
        assert_eq!(params["body"], sheet.body);
        let crate::dialogs_sheet::Sm::CornerJoin { saved, .. } = form else { panic!("the form retains its named sources") };
        crate::dialogs_sheet::swap_corner(saved, &mut inputs);
        let swapped = crate::dialogs_sheet::commands(&app, form, &inputs, &extra).unwrap();
        assert_eq!(swapped[0].1["covering"], covered.to_string());
        assert_eq!(swapped[0].1["covered"], covering.to_string());
        assert_eq!(swapped[0].1["overlap"], "corner_overlap");
        assert_eq!(swapped[0].1["gap"], "corner_gap");
    }

    #[test]
    fn flange_corner_join_dialog_refills_and_swaps_without_losing_edge_overrides() {
        let reference = corner_join_app(solidcraft_engine_app::session());
        let state = reference.session.model.state();
        let sheet = &state.surface_sheets[0];
        let body = state.body(&sheet.body).unwrap();
        let sources = [sheet.bend_source_edge(0, body).unwrap(), sheet.bend_source_edge(1, body).unwrap()];
        let mut session = solidcraft_engine_app::session();
        for (command, params) in [
            ("sketch.create", json!({"plane": "XY", "name": "Base"})),
            ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})),
            ("sketch.finish", json!({})),
            ("sheet.flange", json!({"sketch": "Base"})),
        ] {
            session.execute(command, &params).unwrap();
        }
        let mut app = SolveApp::new(session, Default::default());
        let body = app.session.model.state().surface_sheets[0].body.clone();
        let mut dialog = Dialog::for_command(&app, "sheet.flange").unwrap();
        let points = [Vec3::new(50.0, 0.0, 0.0), Vec3::new(100.0, 30.0, 0.0)];
        dialog.inputs[0].items = points.map(|point| Sel::Edge { body: body.clone(), index: 0, point }).to_vec();
        let Kind::Sheet(crate::dialogs_sheet::Sm::Flange { height, own, height_from, corners, .. }) = &mut dialog.kind else {
            panic!("the command has a flange form")
        };
        *height = "20 mm".into();
        *height_from = 2;
        *own = vec![(points[0], "90 deg".into(), "20 mm".into()), (points[1], "90 deg".into(), "22 mm".into())];
        corners.push(crate::dialogs_sheet::FlangeCorner {
            sources: sources.clone(),
            kind: 1,
            overlap: "1 mm + 0.25 mm".into(),
            gap: "0.2 mm + 0.4 mm".into(),
        });
        let before = serde_json::to_value(&app.session.doc).unwrap();
        let commands = preview_commands(&app, &dialog).unwrap();
        assert_eq!(serde_json::to_value(&app.session.doc).unwrap(), before, "forming a preview must not change the design");
        let (command, params) = &commands[0];
        assert_eq!(command, "sheet.flange");
        assert_eq!(params["corners"][0]["covering"], sources[0].to_string());
        assert_eq!(params["corners"][0]["covered"], sources[1].to_string());
        let reply = app.session.execute(command, params).unwrap();
        let feature = reply["feature"].as_u64().unwrap();
        let mut reopened = for_feature(&app, feature, None).unwrap();
        let reopened_commands = preview_commands(&app, &reopened).unwrap();
        let (edit_command, edit) = &reopened_commands[0];
        assert_eq!(edit_command, "timeline.redefine");
        assert_eq!(edit["command"], "sheet.flange");
        for key in ["corners", "edges", "height", "angle", "height_from"] {
            assert_eq!(edit["params"][key], params[key], "reopened {key}");
        }
        for (mode, overlap, kind) in [(0, "", "butt"), (1, "1 mm + 0.25 mm", "partial_overlap"), (1, "", "full_overlap")] {
            let Kind::Sheet(crate::dialogs_sheet::Sm::Flange { corners, .. }) = &mut reopened.kind else {
                panic!("the feature retains its flange form")
            };
            let corner = corners.first_mut().unwrap();
            corner.kind = mode;
            corner.overlap = overlap.into();
            corner.sources.swap(0, 1);
            let expected = corner.sources.clone();
            let before = serde_json::to_value(&app.session.doc).unwrap();
            let commands = preview_commands(&app, &reopened).unwrap();
            assert_eq!(serde_json::to_value(&app.session.doc).unwrap(), before);
            let (command, edit) = &commands[0];
            let corner = &edit["params"]["corners"][0];
            assert_eq!(corner["covering"], expected[0].to_string());
            assert_eq!(corner["covered"], expected[1].to_string());
            assert_eq!(corner["kind"], kind);
            assert_eq!(corner.get("overlap").is_some(), !overlap.is_empty());
            assert_eq!(corner["gap"], "0.2 mm + 0.4 mm");
            assert_eq!(edit["params"]["edges"], params["edges"]);
            app.session.execute(command, edit).unwrap();
        }
        let Kind::Sheet(crate::dialogs_sheet::Sm::Flange { corners, .. }) = &mut reopened.kind else { panic!("the feature retains its flange form") };
        corners.clear();
        let commands = preview_commands(&app, &reopened).unwrap();
        assert!(commands[0].1["params"].get("corners").is_none(), "cleared choices must not be restored from extras");
        app.session.execute(&commands[0].0, &commands[0].1).unwrap();
        let FeatureKind::SheetFlange { corners, .. } = &app.session.doc.feature(feature).unwrap().kind else { panic!("the feature stays a flange") };
        assert!(corners.is_empty());
    }

    #[test]
    fn flange_corner_join_dialog_discovers_only_actual_new_corner_sources() {
        for existing_flange in [false, true] {
            let mut session = solidcraft_engine_app::session();
            for (command, params) in [
                ("sketch.create", json!({"plane": "XY", "name": "Base"})),
                ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})),
                ("sketch.finish", json!({})),
                ("sheet.flange", json!({"sketch": "Base"})),
            ] {
                session.execute(command, &params).unwrap();
            }
            if existing_flange {
                session.execute("sheet.flange", &json!({"edges": [[50, 0, 0]], "height": 20})).unwrap();
            }
            let params = json!({"edges": if existing_flange { json!([[100, 30, 0]]) } else { json!([[50, 0, 0], [100, 30, 0]]) }, "height": 20});
            let commands = vec![("sheet.flange".to_string(), params.clone())];
            let before = serde_json::to_value(&session.doc).unwrap();
            let preview = session.preview(&commands).unwrap();
            let sources = crate::dialogs_sheet::flange_corner_sources(&preview.before, &preview.after, None);
            assert_eq!(sources.len(), 1, "a new pair or a new flange meeting its neighbour has one corner");
            let built = crate::preview::compute(
                &session,
                &commands,
                crate::preview::Colors {
                    body: [1; 4],
                    added: [2; 4],
                    new_body: [3; 4],
                    removed: [4; 4],
                    lost: [6; 4],
                    selected: [7; 4],
                    mirrored: [6; 4],
                    edge: [5; 4],
                    ghost: false,
                    tint_new: true,
                    glass_new: false,
                    cut_tint: true,
                    replaced_ghost: true,
                    style: 0,
                    wire_edge: [0, 0, 0, 255],
                    hidden_edge: [0, 0, 0, 255],
                },
            )
            .unwrap();
            assert_eq!(built.flange_corners, sources, "the async preview carries the same authoritative pairs");
            assert_eq!(serde_json::to_value(&session.doc).unwrap(), before, "discovery must not change the design");
            let sheet = &preview.after.surface_sheets[0];
            let body = preview.after.body(&sheet.body).unwrap();
            let pair = &sources[0];
            for source in pair {
                let joint = sheet.bend_joint_for_edge_name(source, body).unwrap();
                assert_eq!(sheet.bend_source_edge(joint, body).unwrap(), *source);
            }
            assert!(
                crate::dialogs_sheet::flange_corner_sources(&preview.after, &preview.after, None).is_empty(),
                "old corners are not new-flange choices"
            );
            let reply = session.execute("sheet.flange", &params).unwrap();
            let feature = reply["feature"].as_u64().unwrap();
            let edit = vec![("timeline.redefine".to_string(), json!({"feature": feature, "command": "sheet.flange", "params": params}))];
            let preview = session.preview(&edit).unwrap();
            assert_eq!(crate::dialogs_sheet::flange_corner_sources(&preview.before, &preview.after, Some(feature)), sources);
        }
    }

    #[test]
    fn flange_corner_discovery_ignores_preview_toggle_and_discards_unmatched_overrides() {
        use crate::dialogs_sheet::{FlangeCorner, Sm, discover_flange_corners};

        let mut session = solidcraft_engine_app::session();
        for (command, params) in [
            ("sketch.create", json!({"plane": "XY", "name": "Base"})),
            ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})),
            ("sketch.finish", json!({})),
            ("sheet.flange", json!({"sketch": "Base"})),
        ] {
            session.execute(command, &params).unwrap();
        }
        let app = SolveApp::new(session, Default::default());
        let body = app.session.model.state().surface_sheets[0].body.clone();
        let mut dialog = Dialog::for_command(&app, "sheet.flange").unwrap();
        dialog.preview_enabled = false;
        dialog.inputs[0].items =
            [Vec3::new(50.0, 0.0, 0.0), Vec3::new(100.0, 30.0, 0.0)].map(|point| Sel::Edge { body: body.clone(), index: 0, point }).to_vec();
        discover_flange_corners(&app, &mut dialog);
        let Kind::Sheet(Sm::Flange { corners, corner_pairs, .. }) = &mut dialog.kind else { panic!("expected flange") };
        assert_eq!(corner_pairs.len(), 1);
        corners.push(FlangeCorner { sources: corner_pairs[0].clone(), kind: 0, overlap: String::new(), gap: "MissingParameter".into() });
        discover_flange_corners(&app, &mut dialog);
        assert!(matches!(&dialog.kind, Kind::Sheet(Sm::Flange { corners, corner_pairs, .. }) if corners.len() == 1 && corner_pairs.len() == 1));
        dialog.inputs[0].items.truncate(1);
        discover_flange_corners(&app, &mut dialog);
        assert!(matches!(&dialog.kind, Kind::Sheet(Sm::Flange { corners, corner_pairs, .. }) if corners.is_empty() && corner_pairs.is_empty()));
        assert!(preview_commands(&app, &dialog).unwrap()[0].1.get("corners").is_none());
    }

    #[test]
    fn flange_corner_join_dialog_controls_edit_swap_and_collapse() {
        let mut harness = Harness::new();
        steps(&mut harness, &[json!({"call": "ui.resize", "params": {"width": 1600, "height": 2200}})]);
        for (command, params) in [
            ("parameters.add", json!({"name": "Overlap", "expression": "1.5 mm"})),
            ("sketch.create", json!({"plane": "XY", "name": "Base"})),
            ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})),
            ("sketch.finish", json!({})),
            ("sheet.flange", json!({"sketch": "Base"})),
        ] {
            steps(&mut harness, &[json!({"call": "engine.execute", "params": {"command": command, "params": params}})]);
        }
        let body = harness.app.session.model.state().surface_sheets[0].body.clone();
        let mut dialog = Dialog::for_command(&harness.app, "sheet.flange").unwrap();
        let points = [Vec3::new(50.0, 0.0, 0.0), Vec3::new(100.0, 30.0, 0.0), Vec3::new(50.0, 60.0, 0.0)];
        dialog.inputs[0].items = points.map(|point| Sel::Edge { body: body.clone(), index: 0, point }).to_vec();
        let Kind::Sheet(crate::dialogs_sheet::Sm::Flange { height, own, height_from, .. }) = &mut dialog.kind else {
            panic!("the command has a flange form")
        };
        *height = "20 mm".into();
        *height_from = 2;
        *own = vec![(points[0], "90 deg".into(), "20 mm".into()), (points[1], "90 deg".into(), "22 mm".into())];
        let baseline = preview_commands(&harness.app, &dialog).unwrap()[0].1.clone();
        let before = serde_json::to_value(&harness.app.session.doc).unwrap();
        harness.app.dialog = Some(dialog);
        harness.frames(2);
        assert!(shown(&mut harness).is_none());
        assert_eq!(harness.app.preview.flange_corners.len(), 2);
        harness.frames(1);
        let sources = harness.app.preview.flange_corners[1].clone();
        assert_eq!(harness.app.preview.flange_faces.len(), 2);
        let mapped = &harness.app.preview.flange_faces[1];
        assert!(mapped.faces.iter().all(|faces| !faces.is_empty()));
        assert!(mapped.faces[0].iter().all(|face| !mapped.faces[1].contains(face)), "the two flanges have distinct faces");
        let triangles = mapped.mesh.tri_face.iter().filter(|face| mapped.faces.iter().any(|faces| faces.contains(&(**face as usize)))).count();
        assert!(triangles > 0 && triangles < mapped.mesh.triangles.len(), "hover includes the two flanges but not the base");
        let commands = |harness: &Harness| preview_commands(&harness.app, harness.app.dialog.as_ref().unwrap()).unwrap();
        assert!(commands(&harness)[0].1.get("corners").is_none(), "showing the default must not save an override");
        let first_heading = crate::scenario::rect_of("dialog:card_header:Corner 1").unwrap();
        assert!(crate::scenario::rect_of("dialog:card_header:Corner 2").is_some());
        assert!(crate::scenario::rect_of("dialog:corner_swap").is_none());
        assert!(crate::scenario::rect_of("dialog:ui.surface_corner_overlap").is_none());
        let chooser = crate::scenario::rect_of("dialog:segments:ui.surface_corner_type").unwrap();
        assert!(crate::scenario::rect_of("dialog:ui.surface_corner_covering").is_none(), "raw covering rim names are not form rows");
        assert!(crate::scenario::rect_of("dialog:ui.surface_corner_covered").is_none(), "raw covered rim names are not form rows");

        steps(&mut harness, &[json!({"click": {"handle": "dialog:ui.surface_corner_type:Overlap"}})]);
        harness.frames(2);
        assert!(shown(&mut harness).is_none());
        assert_eq!(commands(&harness)[0].1["corners"].as_array().unwrap().len(), 1, "Corner 1 retains the rule default");
        assert_eq!(commands(&harness)[0].1["corners"][0]["kind"], "full_overlap");
        assert_eq!(commands(&harness)[0].1["corners"][0]["covering"], sources[0].to_string());
        assert_eq!(crate::scenario::rect_of("dialog:segments:ui.surface_corner_type").unwrap().min.x, chooser.min.x);
        steps(&mut harness, &[json!({"click": {"handle": "dialog:corner_swap"}})]);
        assert!(shown(&mut harness).is_none());
        assert_eq!(commands(&harness)[0].1["corners"][0]["covering"], sources[1].to_string());
        assert!(harness.app.preview.corner_hover().is_none(), "swap is outside the hover-sensitive header");
        for index in 0..2 {
            harness.app.preview.hovered_corner = Some(index);
            let highlight = crate::viewport::build_highlight(&harness.app);
            assert!(
                highlight.blocks.iter().any(|block| block.bytes.opaque.iter().any(|range| !range.is_empty())),
                "corner {index} renders its hover faces"
            );
            if index == 0 {
                let first_key = highlight.blocks.last().unwrap().key;
                harness.app.preview.hovered_corner = Some(1);
                let second = crate::viewport::build_highlight(&harness.app);
                assert_ne!(first_key, second.blocks.last().unwrap().key, "moving between corners invalidates the face-highlight cache");
            }
        }
        harness.app.preview.hovered_corner = None;

        let Kind::Sheet(crate::dialogs_sheet::Sm::Flange { corners, .. }) = &mut harness.app.dialog.as_mut().unwrap().kind else {
            panic!("the flange form is open")
        };
        corners[0].overlap = "1 mm".into();
        corners[0].gap = "0.6 mm".into();
        harness.frames(2);
        assert!(shown(&mut harness).is_none());
        let partial = commands(&harness);
        assert_eq!(partial[0].1["corners"][0]["kind"], "partial_overlap");
        assert!(partial[0].1["corners"][0].get("overlap").is_some());
        assert_eq!(partial[0].1["corners"][0]["gap"], "0.6 mm");
        assert!(harness.app.preview.corner_hover().is_none(), "leaving the corner heading clears its highlight");
        let thickness = harness.app.session.model.state().surface_sheets[0].sheet.thickness;
        for text in ["0 mm".to_string(), "-1 mm".to_string(), format!("{} mm", thickness + 0.5)] {
            let error = crate::dialogs_sheet::corner_overlap_error(&harness.app.session.doc, 1, &text, Some(thickness)).unwrap();
            assert!(error.contains(&crate::length_input::shown(&harness.app.session.doc, thickness)), "{error}");
        }
        for text in ["1 mm + 0.5 mm".to_string(), "Overlap".to_string(), format!("{thickness} mm")] {
            assert!(crate::dialogs_sheet::corner_overlap_error(&harness.app.session.doc, 1, &text, Some(thickness)).is_none());
        }
        let inch_doc = solidcraft_engine::doc::Document { units: "in".into(), ..Default::default() };
        assert!(crate::dialogs_sheet::corner_overlap_error(&inch_doc, 1, "0.05", Some(thickness)).is_none());
        assert!(crate::dialogs_sheet::corner_overlap_error(&inch_doc, 1, "0.2", Some(thickness)).unwrap().contains("in"));
        for kind in [0, 2] {
            assert!(crate::dialogs_sheet::corner_overlap_error(&harness.app.session.doc, kind, "not an expression", Some(thickness)).is_none());
        }
        let Kind::Sheet(crate::dialogs_sheet::Sm::Flange { corners, .. }) = &mut harness.app.dialog.as_mut().unwrap().kind else {
            panic!("the flange form is open")
        };
        corners[0].overlap = "Overlap".into();
        harness.frames(2);
        assert!(shown(&mut harness).is_none());
        assert_eq!(commands(&harness)[0].1["corners"][0]["overlap"], "Overlap", "the authored parameter is not replaced by its value");
        let Kind::Sheet(crate::dialogs_sheet::Sm::Flange { corners, .. }) = &mut harness.app.dialog.as_mut().unwrap().kind else {
            panic!("the flange form is open")
        };
        corners[0].overlap = format!("{} mm", thickness + 0.5);
        harness.frames(2);
        assert!(shown(&mut harness).unwrap().contains("sheet thickness"));
        let error =
            crate::dialogs_sheet::corner_overlap_error(&harness.app.session.doc, 1, &format!("{} mm", thickness + 0.5), Some(thickness)).unwrap();
        let warning = crate::scenario::rect_of(&format!("dialog:status:{error}")).unwrap();
        let second_heading = crate::scenario::rect_of("dialog:card_header:Corner 2").unwrap();
        assert!(warning.min.y > second_heading.max.y, "the wrapping error belongs to Corner 2");
        assert_eq!(
            crate::scenario::rect_of("dialog:card_header:Corner 1"),
            Some(first_heading),
            "the untouched corner is neither removed nor renumbered"
        );
        assert!(harness.app.preview.flange_faces.is_empty());
        assert!(harness.app.preview.corner_hover().is_none(), "a refused preview never leaves stale face highlights");
        assert_eq!(commands(&harness)[0].1["corners"][0]["overlap"], format!("{} mm", thickness + 0.5));
        assert_eq!(commands(&harness)[0].1["corners"].as_array().unwrap().len(), 1, "the other corner never becomes an implicit override");
        assert_eq!(serde_json::to_value(&harness.app.session.doc).unwrap(), before, "invalid input cannot change the document");
        let Kind::Sheet(crate::dialogs_sheet::Sm::Flange { corners, .. }) = &mut harness.app.dialog.as_mut().unwrap().kind else {
            panic!("the flange form is open")
        };
        corners[0].overlap = "1 mm".into();
        harness.frames(2);
        assert!(shown(&mut harness).is_none(), "correcting Corner 2 restores the actual preview");
        assert_eq!(harness.app.preview.flange_faces.len(), 2);
        assert!(crate::scenario::rect_of(&format!("dialog:status:{error}")).is_none());
        steps(&mut harness, &[json!({"click": {"handle": "dialog:ui.surface_corner_type:Rip"}})]);
        assert!(shown(&mut harness).is_none());
        let butt = commands(&harness);
        assert_eq!(butt[0].1["corners"][0]["kind"], "butt");
        assert!(butt[0].1["corners"][0].get("overlap").is_none());
        for key in ["edges", "height", "angle", "height_from"] {
            assert_eq!(butt[0].1[key], baseline[key], "the corner controls preserve {key}");
        }

        assert!(crate::scenario::rect_of("dialog:ui.surface_corner_overlap").is_none());
        assert!(crate::scenario::rect_of("dialog:corner_swap").is_none());
        steps(&mut harness, &[json!({"click": {"handle": "dialog:ui.surface_corner_type:Overlap"}})]);
        let reopened = commands(&harness);
        assert_eq!(reopened[0].1["corners"][0]["covering"], sources[1].to_string());
        assert_eq!(reopened[0].1["corners"][0]["overlap"], "1 mm");
        steps(&mut harness, &[json!({"click": {"handle": "dialog:card_header:Corner 2"}})]);
        assert!(shown(&mut harness).is_none());
        assert!(crate::scenario::rect_of("dialog:ui.surface_corner_overlap").is_none());
        assert_eq!(commands(&harness), reopened, "collapsing does not edit the corner");
        assert_eq!(serde_json::to_value(&harness.app.session.doc).unwrap(), before, "form interaction changes only the preview");
        harness.app.dialog.as_mut().unwrap().inputs[0].items.pop();
        harness.frames(2);
        assert!(shown(&mut harness).is_none());
        harness.frames(1);
        assert_eq!(harness.app.preview.flange_corners.len(), 1);
        assert!(crate::scenario::rect_of("dialog:card_header:Corner 2").is_none(), "new picks discard stale corner discovery");
        harness.app.dialog.as_mut().unwrap().inputs[0].items.push(Sel::Edge { body, index: 0, point: points[2] });
        harness.frames(2);
        assert!(shown(&mut harness).is_none());
        assert_eq!(harness.app.preview.flange_corners.len(), 2);
        assert!(commands(&harness)[0].1.get("corners").is_none());
        steps(&mut harness, &[json!({"key": "Enter"})]);
        assert!(harness.app.dialog.is_none());
        harness.frames(1);
        assert!(harness.app.preview.corner_hover().is_none(), "closing the flange dialog clears its hover mapping");
        let FeatureKind::SheetFlange { corners, .. } = &harness.app.session.doc.features.last().unwrap().kind else { panic!("OK creates a flange") };
        assert!(corners.is_empty(), "a discarded corner is not restored when applying");
    }

    #[test]
    fn selected_plane_axis_and_angle_build_a_preview() {
        let app = SolveApp::new(Session::default(), Default::default());
        let mut dialog = Dialog::for_command(&app, "construct.plane.at_angle").expect("the command has a dialog");
        dialog.inputs[0].items = vec![Sel::Plane { name: "XY".into(), feature: None }];
        dialog.inputs[1].items = vec![Sel::Axis { name: "X".into(), feature: None }];
        if let Kind::AnglePlane { angle, .. } = &mut dialog.kind {
            *angle = "30 deg".into();
        }

        assert!(dialog.previews());
        let commands = preview_commands(&app, &dialog).expect("the selected inputs form a command");
        assert_eq!(commands.first().map(|(_, params)| params["angle"].as_str()), Some(Some("30 deg")));
        let preview = crate::preview::compute(
            &app.session,
            &commands,
            crate::preview::Colors {
                body: [1; 4],
                added: [2; 4],
                new_body: [3; 4],
                removed: [4; 4],
                lost: [6; 4],
                selected: [7; 4],
                mirrored: [6; 4],
                edge: [5; 4],
                ghost: false,
                tint_new: true,
                cut_tint: true,
                replaced_ghost: true,
                glass_new: false,
                style: 0,
                wire_edge: [0, 0, 0, 255],
                hidden_edge: [0, 0, 0, 255],
            },
        )
        .expect("the angled plane previews");

        assert!(!preview.scene.xray.is_empty(), "the preview contains the translucent construction plane");
    }

    /// #17274: a sketch line alone, Plane left empty, previews the tilted plane as a picked plane
    /// and axis do: the plane through the line, square to its sketch at 0 degrees, drawn see-through.
    #[test]
    fn one_sketch_line_builds_the_tilted_preview_plane() {
        let mut session = solidcraft_engine_app::session();
        let sketch = session.execute("sketch.create", &json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        session.execute("sketch.line", &json!({"points":[[0,0],[30,0]],"ids":["hinge"]})).unwrap();
        session.execute("sketch.finish", &json!({})).unwrap();
        let app = SolveApp::new(session, Default::default());
        let mut dialog = Dialog::for_command(&app, "construct.plane.at_angle").expect("the command has a dialog");
        dialog.inputs[1].items = vec![Sel::SketchCurve { id: "hinge".into(), sketch: Some(sketch) }];
        assert!(dialog.previews());
        let commands = preview_commands(&app, &dialog).expect("the sketch line alone forms a command");
        let sent = json!({"axis": {"sketch": sketch, "curve": "hinge"}, "angle": "45 deg", "direction_only": false});
        assert_eq!(commands.first().map(|(_, params)| params.clone()), Some(sent));
        // Square to XY through the line at 0 degrees, turned 45 degrees about +X: the plane's
        // own axes are X and (0, -1, 1)/sqrt 2, so its normal is (0, -1, -1)/sqrt 2.
        let r = std::f64::consts::FRAC_1_SQRT_2;
        let preview = app.session.preview(&commands).expect("the plane previews");
        let new: Vec<_> = preview.after.construct.iter().filter(|c| !preview.before.construct.contains(c)).collect();
        let [construct] = new.as_slice() else { panic!("one new plane: {new:?}") };
        let solidcraft_engine::doc::construct::ConstructGeom::Plane(plane) = construct.geom else { panic!("{construct:?}") };
        assert!(plane.origin.len() < 1e-9 && plane.normal().dist(Vec3::new(0.0, -r, -r)) < 1e-9, "{plane:?}");
        let colors = crate::preview::Colors {
            body: [1; 4],
            added: [2; 4],
            new_body: [3; 4],
            removed: [4; 4],
            lost: [6; 4],
            selected: [7; 4],
            mirrored: [6; 4],
            edge: [5; 4],
            ghost: false,
            tint_new: true,
            cut_tint: true,
            replaced_ghost: true,
            glass_new: false,
            style: 0,
            wire_edge: [0, 0, 0, 255],
            hidden_edge: [0, 0, 0, 255],
        };
        let built = crate::preview::compute(&app.session, &commands, colors).expect("the tilted plane previews");
        // Two triangles of the 20 mm square, drawn see-through as the plane from a base is.
        assert_eq!(built.scene.xray.len(), 6 * crate::gpu::TRI_SIZE, "the preview contains the translucent construction plane");
    }

    /// #20233: with only a body edge picked as the axis, Plane at Angle makes its plane without a
    /// reference plane (the command measures from a flat face along the edge); with neither a plane
    /// nor an edge it still asks for a plane.
    #[test]
    fn an_edge_alone_builds_a_plane_at_angle() {
        let mut session = solidcraft_engine_app::session();
        session.execute("solid.box", &serde_json::json!({"length": 40, "width": 30, "height": 20})).unwrap();
        let app = SolveApp::new(session, Default::default());
        let mut dialog = Dialog::for_command(&app, "construct.plane.at_angle").expect("the command has a dialog");
        dialog.inputs[1].items = vec![Sel::Edge { body: "Body1".into(), index: 0, point: Vec3::new(20.0, 0.0, 20.0) }];
        let commands = preview_commands(&app, &dialog).expect("an edge alone forms a command");
        let (id, params) = commands.first().unwrap();
        assert_eq!(id, "construct.plane.at_angle");
        assert!(params.get("base").is_none(), "{params}");
        let mut session = app.session.scratch();
        session.execute(id, params).expect("the command makes the plane from the edge");
        dialog.inputs[1].items.clear();
        assert_eq!(preview_commands(&app, &dialog).err().as_deref(), Some("select a plane first"));
    }

    #[test]
    fn one_axis_keeps_a_saved_fixed_base_and_never_replaces_a_missing_edit_base() {
        let mut app = SolveApp::new(solidcraft_engine_app::session(), Default::default());
        let base = json!({"origin": [0.0, 0.0, 7.0], "x_dir": [1.0, 0.0, 0.0], "y_dir": [0.0, 1.0, 0.0]});
        let id = app.session.execute("construct.plane.at_angle", &json!({"base": base, "axis": "X", "angle": "30 deg"})).unwrap()["feature"]
            .as_u64()
            .unwrap();
        let mut dialog = for_feature(&app, id, None).expect("the fixed-base plane opens for editing");
        assert!(dialog.inputs[0].items.is_empty(), "a fixed base is not a picked face");
        let commands = preview_commands(&app, &dialog).expect("the saved fixed base is kept");
        assert_eq!(commands[0].1["params"]["base"], base);
        assert!(commands[0].1["params"].get("through_axis").is_none(), "the fixed base is not moved onto the axis");
        dialog.extra.remove("base");
        assert_eq!(preview_commands(&app, &dialog).err().as_deref(), Some("select a plane first"), "a missing saved base needs replacing");
    }

    /// #28545: with a plane picked too, a sketch line as the axis goes to the command by
    /// reference, not as the fixed line it lies on now, so the plane follows the sketch. Edit
    /// Feature shows the line again.
    #[test]
    fn a_plane_and_a_sketch_line_build_a_plane_that_keeps_the_line() {
        let mut session = solidcraft_engine_app::session();
        let sketch = session.execute("sketch.create", &json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        session.execute("sketch.line", &json!({"points":[[0,10],[30,10]],"ids":["hinge"]})).unwrap();
        session.execute("sketch.line", &json!({"points":[[30,20],[0,20]],"ids":["back"]})).unwrap();
        session.execute("sketch.finish", &json!({})).unwrap();
        let mut app = SolveApp::new(session, Default::default());
        let mut dialog = Dialog::for_command(&app, "construct.plane.at_angle").expect("the command has a dialog");
        dialog.inputs[0].items = vec![Sel::Plane { name: "XZ".into(), feature: None }];
        dialog.inputs[1].items = vec![Sel::SketchCurve { id: "hinge".into(), sketch: Some(sketch) }];
        let commands = preview_commands(&app, &dialog).expect("a plane and a sketch line form a command");
        let (id, params) = commands.first().unwrap();
        assert_eq!(params["axis"], json!({"sketch": sketch, "curve": "hinge"}), "the line by reference: {params}");
        assert_eq!(params["base"], json!("XZ"), "{params}");
        app.session.execute(id, params).expect("the command makes the plane");
        let made = app.session.doc.features.last().unwrap();
        let FeatureKind::ConstructionPlane { plane: solidcraft_engine::doc::PlaneRef::AtAngle { line, .. } } = &made.kind else {
            panic!("{:?}", made.kind)
        };
        assert!(
            matches!(line.as_deref(), Some(solidcraft_engine::doc::construct::GeoRef::SketchCurve { curve, .. }) if curve == "hinge"),
            "the feature keeps the line: {line:?}"
        );
        let edit = for_feature(&app, made.id, None).expect("the plane edits");
        assert!(matches!(&edit.inputs[1].items[..], [Sel::SketchCurve { id, .. }] if id == "hinge"), "{:?}", edit.inputs[1].items);
        // A line drawn right to left: the handle turns about the direction the model gives the
        // followed line (+X), not the way the line was drawn, so it turns as the plane does.
        dialog.inputs[1].items = vec![Sel::SketchCurve { id: "back".into(), sketch: Some(sketch) }];
        let (_, dir) = angle_axis(&app, &dialog).expect("the line is an axis");
        assert!(dir.x > 0.99, "{dir:?}");
    }

    /// A box, and a hole dialog with a position picked on its top.
    fn hole_dialog() -> Harness {
        let mut h = Harness::new();
        steps(
            &mut h,
            &[
                json!({"call": "engine.execute", "params": {"command": "solid.box", "params": {"length": 50, "width": 30, "height": 20}}}),
                json!({"call": "ui.view", "params": {"view": "iso"}}),
                json!({"start": "solid.hole"}),
                json!({"click": {"world": [25, 15, 20]}}),
            ],
        );
        h
    }

    /// A sketch, a second sketch after it, and `command` made from the first; the edit dialog
    /// of that feature open, so the history marker sits on the second sketch.
    fn edit_dialog(command: &str, params: Value) -> (Harness, u64) {
        let mut h = Harness::new();
        let mut sketches = Vec::new();
        for plane in ["XY", "XZ"] {
            let created = h.app.run("sketch.create", json!({"plane": plane})).unwrap();
            sketches.push(created["sketch"].as_u64().unwrap());
            h.app.run("sketch.rectangle.two_point", json!({"p0": [2, 0], "p1": [4, 3]})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
        }
        let mut params = params;
        params["sketch"] = json!(sketches[0]);
        h.app.run(command, params).unwrap();
        let feature = h.app.session.doc.features.last().unwrap().id;
        assert!(!solidcraft_engine::view::sketch_shown(&h.app.session, sketches[0]));
        h.app.edit_feature(feature);
        h.frames(1);
        assert_eq!(h.app.session.feature_edit_sketch, Some(sketches[0]), "{command}");
        assert!(solidcraft_engine::view::sketch_shown(&h.app.session, sketches[0]), "{command}");
        (h, sketches[0])
    }

    #[test]
    fn editing_shows_the_sketch_until_the_dialog_closes() {
        let closes: [(&str, fn(&mut Harness)); 5] = [
            ("OK", |h| steps(h, &[json!({"key": "Enter"})])),
            ("Esc", |h| steps(h, &[json!({"key": "Escape"})])),
            ("Cancel", |h| cancel(&mut h.app)),
            ("another tool", |h| steps(h, &[json!({"start": "solid.box"})])),
            ("new design", |h| {
                h.app.run("file.new", json!({})).unwrap();
            }),
        ];
        for (command, params) in [("solid.extrude", json!({"distance": 5})), ("solid.revolve", json!({"axis": "y"}))] {
            for (how, close) in closes {
                let (mut h, sketch) = edit_dialog(command, params.clone());
                close(&mut h);
                h.frames(1);
                assert!(h.app.dialog.as_ref().is_none_or(|d| d.editing.is_none()), "{command} {how}");
                assert_eq!(h.app.session.feature_edit_sketch, None, "{command} {how}");
                // A new design has no such sketch; in the edited one it is hidden again.
                if h.app.session.doc.feature(sketch).is_some() {
                    assert!(!solidcraft_engine::view::sketch_shown(&h.app.session, sketch), "{command} {how}");
                }
            }
        }
    }

    /// One Escape closes an edit dialog opened from its History row, also when its value names a parameter
    /// and the field lists the longer names (`T` lists `tan(`, #9084).
    #[test]
    fn one_escape_closes_an_edit_dialog_whose_value_names_a_parameter() {
        for name in ["Plate", "Corners", "Hole"] {
            let mut h = Harness::new();
            for (command, params) in [
                ("parameters.add", json!({"name": "T", "expression": "3 mm"})),
                ("parameters.add", json!({"name": "R", "expression": "5 mm"})),
                ("sketch.create", json!({"plane": "XY"})),
                ("sketch.rectangle.two_point", json!({"p0": [-40, -25], "p1": [40, 25]})),
                ("sketch.finish", json!({})),
                ("solid.extrude", json!({"distance": "T", "name": "Plate"})),
                ("solid.fillet", json!({"edges": [[40, 25, 1.5], [-40, 25, 1.5]], "radius": "R", "name": "Corners"})),
                ("solid.hole", json!({"position": [0, 0, 3], "diameter": 3.4, "name": "Hole"})),
            ] {
                h.app.run(command, params).unwrap();
            }
            h.frames(2);
            steps(&mut h, &[json!({"click": {"handle": format!("timeline:{name}")}, "double": true}), json!({"frames": 30})]);
            assert!(h.app.dialog.as_ref().is_some_and(|d| d.editing.is_some()), "{name}: the edit dialog opened");
            if name != "Hole" {
                assert!(h.ctx.memory(|m| m.focused()).is_some(), "{name}: its value field has the keyboard");
                assert!(crate::expression_complete::popup_state(&h.ctx).is_some(), "{name}: the field lists longer names");
            }
            steps(&mut h, &[json!({"key": "Escape"}), json!({"frames": 2})]);
            assert!(h.app.dialog.as_ref().is_none_or(|d| d.editing.is_none()), "{name}: one Escape closes the dialog");
        }
    }

    /// #8087: a Hole whose sketch lost one of its points opens for editing without that point,
    /// and OK saves the Hole with the points that are left, clearing its warning.
    #[test]
    fn editing_a_hole_drops_points_gone_from_its_sketch() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 20, "height": 10})).unwrap();
        h.app.run("sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Pts"})).unwrap();
        h.app.run("sketch.point", json!({"point": [15, 10], "id": "a"})).unwrap();
        h.app.run("sketch.point", json!({"point": [45, 10], "id": "b"})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.hole", json!({"sketch": "Pts", "points": ["a", "b"], "diameter": 8, "name": "Holes"})).unwrap();
        h.app.run("sketch.edit", json!({"sketch": "Pts"})).unwrap();
        h.app.run("sketch.delete", json!({"entities": ["b"]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let warning = |h: &Harness| h.app.session.model.results.iter().find(|r| r.name == "Holes").and_then(|r| r.warning.clone());
        assert!(warning(&h).is_some_and(|w| w.contains("`b`")), "{:?}", warning(&h));

        let feature = h.app.session.doc.find_feature("Holes").unwrap().id;
        h.app.edit_feature(feature);
        h.frames(1);
        let items = h.app.dialog.as_ref().and_then(|d| d.inputs.first()).map(|i| i.items.clone()).unwrap_or_default();
        assert!(matches!(items.as_slice(), [Sel::SketchPoint { id }] if id.ends_with(":a")), "{items:?}");
        steps(&mut h, &[json!({"key": "Enter"})]);
        h.frames(1);
        let f = h.app.session.doc.find_feature("Holes").unwrap();
        assert!(matches!(&f.kind, FeatureKind::Hole { points: Some(sp), .. } if sp.ids == ["a"]), "{:?}", f.kind);
        assert_eq!(warning(&h), None);
    }

    /// #17445: Edit Hole names the sketch and the point a Hole on sketch points is placed on,
    /// not the internal `sketch:point` id.
    #[test]
    fn editing_a_hole_names_the_sketch_of_its_points() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 20, "height": 10})).unwrap();
        h.app.run("sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Hole points"})).unwrap();
        h.app.run("sketch.point", json!({"point": [15, 10], "id": "v1"})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.hole", json!({"sketch": "Hole points", "points": ["v1"], "diameter": 8, "name": "Holes"})).unwrap();
        let feature = h.app.session.doc.find_feature("Holes").unwrap().id;
        h.app.edit_feature(feature);
        h.frames(1);
        let d = h.app.dialog.as_ref().unwrap();
        let input = &d.inputs[0];
        assert!(matches!(input.items.as_slice(), [Sel::SketchPoint { id }] if id.ends_with(":v1")), "{:?}", input.items);
        let label = selection_label(&h.app.session, h.app.preferences.origin_plane_names, d, input, &input.items[0]);
        assert_eq!(label, "Point 1 · Hole points");
    }

    fn set_depth(h: &mut Harness, depth: &str) {
        steps(h, &[json!({"click": {"handle": "dialog:Depth"}}), json!({"key": "A", "cmd": true}), json!({"text": depth})]);
    }

    #[test]
    fn recessed_drill_point_controls_and_payload_follow_the_bottom_choice() {
        for recessed in [1, 2] {
            let mut h = hole_dialog();
            if let Kind::Hole { kind, opts, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
                *kind = recessed;
                opts.angled = true;
                opts.tip_angle = "118 deg".into();
            }
            h.frames(2);
            assert!(crate::scenario::rect_of("dialog:widget:Drill Point").is_some());
            assert!(crate::scenario::rect_of("dialog:widget:Tip Angle").is_some());
            let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
            assert_eq!(commands[0].1["tip_angle"], "118 deg");
            if let Kind::Hole { opts, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
                opts.angled = false;
            }
            h.frames(2);
            assert!(crate::scenario::rect_of("dialog:widget:Tip Angle").is_none());
            assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1.get("tip_angle").is_none());
            if let Kind::Hole { opts, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
                opts.all = true;
            }
            h.frames(2);
            assert!(crate::scenario::rect_of("dialog:widget:Drill Point").is_none());
        }
    }

    /// #17908: the Far Side row shows for a hole that comes out of the part, sends its seat, and
    /// an edited hole opens with the seat it has.
    #[test]
    fn far_side_seat_row_sends_its_seat_and_edits_keep_it() {
        let mut h = hole_dialog();
        h.frames(2);
        assert!(crate::scenario::rect_of("dialog:widget:ui.hole_far_side").is_none(), "a blind hole has no far side");
        if let Kind::Hole { opts, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
            opts.all = true;
            opts.far = 2;
            opts.far_diameter = "12 mm".into();
        }
        h.frames(2);
        assert!(crate::scenario::rect_of("dialog:widget:ui.hole_far_side").is_some());
        // Its sizes stand in the section, at the bottom of the hole.
        assert!(crate::scenario::rect_of("dialog:widget:ui.hole_far_cs_angle").is_some());
        assert!(crate::scenario::rect_of("dialog:widget:ui.hole_far_cs_diameter").is_some());
        let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert_eq!(commands[0].1["far"], json!({"type": "countersink", "cs_diameter": "12 mm", "cs_angle": "90 deg"}));
        // Distance: a seat already chosen is kept and sent (the engine refuses it on a hole that
        // doesn't come out); with none chosen, the row goes and nothing is sent.
        if let Kind::Hole { opts, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
            opts.all = false;
        }
        assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1.get("far").is_some());
        if let Kind::Hole { opts, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
            opts.far = 0;
        }
        h.frames(2);
        assert!(crate::scenario::rect_of("dialog:widget:ui.hole_far_side").is_none(), "a blind hole without a seat has no Far Side row");
        assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1.get("far").is_none());

        let mut h = Harness::new();
        h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 40, "height": 10})).unwrap();
        let far = json!({"type": "counterbore", "cb_diameter": "11 mm", "cb_depth": "3 mm"});
        h.app.run("solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6, "far": far, "name": "H"})).unwrap();
        let feature = h.app.session.doc.find_feature("H").unwrap().id;
        h.app.edit_feature(feature);
        h.frames(1);
        let Some(Kind::Hole { opts, .. }) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("not the Hole window") };
        assert_eq!((opts.far, opts.far_diameter.as_str(), opts.far_depth.as_str()), (1, "11 mm", "3 mm"));
        assert_eq!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1["params"]["far"], far);

        // A hole whose depth ends on the far face keeps its seat through an edit: the row shows,
        // and the seat is sent again.
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 40, "height": 10})).unwrap();
        h.app
            .run("solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6, "depth": 10, "far": far, "name": "D"}))
            .unwrap();
        let feature = h.app.session.doc.find_feature("D").unwrap().id;
        h.app.edit_feature(feature);
        h.frames(2);
        assert!(crate::scenario::rect_of("dialog:widget:ui.hole_far_side").is_some(), "a fixed-depth hole with a far seat shows it");
        assert_eq!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1["params"]["far"], far);
    }

    /// #25466: the Hole dialog exposes Target Bodies in both Single and Multiple placement,
    /// letting a sketch-point hole drill through a wall into a part behind it, and restoring
    /// API-set `participants` when editing the feature.
    #[test]
    fn hole_dialog_target_bodies_picks_multiple_bodies_and_round_trips_on_edit() {
        let setup = || {
            let mut h = Harness::new();
            h.app.home.open = false;
            h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 40, "height": 10, "body_name": "Wall"})).unwrap();
            h.app
                .run("solid.box", json!({"corner": [0, 0, -12], "length": 40, "width": 40, "height": 10, "operation": "new", "body_name": "Back"}))
                .unwrap();
            h.app
                .run("solid.box", json!({"corner": [0, 0, -24], "length": 40, "width": 40, "height": 10, "operation": "new", "body_name": "Third"}))
                .unwrap();
            let sk = h.app.run("sketch.create", json!({"plane": {"face": [20, 20, 10]}, "name": "HoleSk"})).unwrap()["sketch"].as_u64().unwrap();
            h.app.run("sketch.point", json!({"point": [20, 20], "id": "h1"})).unwrap();
            let pt = "h1".to_string();
            h.app.run("sketch.finish", json!({})).unwrap();
            h.frames(2);
            (h, sk, pt)
        };
        let has_bore = |h: &Harness, body: &str| {
            let st = h.app.session.model.state();
            let b = &st.body(body).unwrap().body;
            (0..b.face_count())
                .any(|f| matches!(solidcraft_engine::kernel::face_surface(b, f), Some(solidcraft_engine::kernel::FaceSurface::Cylinder { .. })))
        };
        let target_names =
            |h: &Harness| h.app.dialog.as_ref().and_then(|d| d.inputs.iter().find(|i| i.label == targets::TARGETS)).map(|i| i.items.body_names());

        // 1. Multiple (sketch-point) hole through Wall into Back, leaving Third intact;
        //    switching Single <-> Multiple keeps Target Bodies picked.
        let (mut h, sk, pt) = setup();
        h.app.start("solid.hole");
        h.frames(2);
        assert_eq!(target_names(&h), Some(vec![]), "Single Hole shows Target Bodies");
        {
            let d = h.app.dialog.as_mut().unwrap();
            set_hole_placement(d, true);
            d.inputs[0].items.push(Sel::SketchPoint { id: format!("{sk}:{pt}") });
            let t = d.inputs.iter_mut().find(|i| i.label == targets::TARGETS).unwrap();
            t.items.push(Sel::Body { name: "Wall".into() });
            t.items.push(Sel::Body { name: "Back".into() });
            // Toggling Multiple -> Single -> Multiple retains the picked Target Bodies.
            set_hole_placement(d, false);
            assert_eq!(d.inputs.iter().find(|i| i.label == targets::TARGETS).unwrap().items.body_names(), vec!["Wall", "Back"]);
            set_hole_placement(d, true);
            d.inputs[0].items.push(Sel::SketchPoint { id: format!("{sk}:{pt}") });
            if let Kind::Hole { opts, .. } = &mut d.kind {
                opts.all = true;
            }
        }
        h.frames(2);
        assert_eq!(target_names(&h), Some(vec!["Wall".into(), "Back".into()]));
        h.step(&json!({"widget": "OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
        assert!(has_bore(&h, "Wall"), "Wall must be drilled");
        assert!(has_bore(&h, "Back"), "Back must be drilled");
        assert!(!has_bore(&h, "Third"), "unpicked Third must remain uncut");
        assert_eq!(h.app.session.doc.features.last().unwrap().participants, vec!["Wall", "Back"]);

        // 2. API-created hole with explicit participants shows them on Edit Feature, updates them
        //    when edited, and returns to automatic scoping when cleared.
        let (mut h, sk, pt) = setup();
        h.app.run("solid.hole", json!({"sketch": sk, "points": [pt], "diameter": 6, "participants": ["Wall", "Back"], "name": "ApiHole"})).unwrap();
        assert!(has_bore(&h, "Wall") && has_bore(&h, "Back") && !has_bore(&h, "Third"));
        let id = h.app.session.doc.find_feature("ApiHole").unwrap().id;
        h.app.edit_feature(id);
        h.frames(2);
        assert_eq!(target_names(&h), Some(vec!["Wall".into(), "Back".into()]), "Edit Feature restores API participants");
        // Restrict to Wall only.
        {
            let d = h.app.dialog.as_mut().unwrap();
            let t = d.inputs.iter_mut().find(|i| i.label == targets::TARGETS).unwrap();
            t.items = vec![Sel::Body { name: "Wall".into() }];
        }
        h.frames(2);
        h.step(&json!({"widget": "OK"})).unwrap();
        assert!(h.app.dialog.is_none());
        assert_eq!(h.app.session.doc.feature(id).unwrap().participants, vec!["Wall"]);
        assert!(has_bore(&h, "Wall") && !has_bore(&h, "Back"));
        // Undo restores Wall + Back.
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(has_bore(&h, "Wall") && has_bore(&h, "Back"));
        // Clearing Target Bodies returns to automatic scoping (sketch's host Wall).
        h.app.edit_feature(id);
        h.frames(2);
        h.app.dialog.as_mut().unwrap().inputs.iter_mut().find(|i| i.label == targets::TARGETS).unwrap().items.clear();
        h.frames(2);
        h.step(&json!({"widget": "OK"})).unwrap();
        assert!(h.app.dialog.is_none());
        assert_eq!(h.app.session.doc.feature(id).unwrap().participants, vec!["Wall"]);
        assert!(has_bore(&h, "Wall") && !has_bore(&h, "Back"));

        // 3. A wildcard `["*"]` hole keeps `["*"]` when edited without picking Target Bodies.
        let (mut h, sk, pt) = setup();
        h.app.run("solid.hole", json!({"sketch": sk, "points": [pt], "diameter": 6, "participants": ["*"], "name": "AllHole"})).unwrap();
        assert!(has_bore(&h, "Wall") && has_bore(&h, "Back") && has_bore(&h, "Third"));
        let id = h.app.session.doc.find_feature("AllHole").unwrap().id;
        h.app.edit_feature(id);
        h.frames(2);
        assert_eq!(target_names(&h), Some(vec![]), "wildcard is not shown as a body chip");
        h.step(&json!({"widget": "OK"})).unwrap();
        assert!(h.app.dialog.is_none());
        assert_eq!(h.app.session.doc.feature(id).unwrap().participants, vec!["*"]);
        assert!(has_bore(&h, "Wall") && has_bore(&h, "Back") && has_bore(&h, "Third"));

        // Picking a body and then clearing Target Bodies on that wildcard Hole discards `["*"]`
        // and returns it to automatic scoping (only the sketch's host Wall).
        h.app.edit_feature(id);
        h.frames(2);
        {
            let d = h.app.dialog.as_mut().unwrap();
            let ti = d.inputs.iter().position(|i| i.label == targets::TARGETS).unwrap();
            d.active = ti;
            d.pick(&h.app.session, Sel::Body { name: "Wall".into() });
            clear_input(d, ti);
        }
        h.frames(2);
        h.step(&json!({"widget": "OK"})).unwrap();
        assert!(h.app.dialog.is_none());
        assert_eq!(h.app.session.doc.feature(id).unwrap().participants, vec!["Wall"]);
        assert!(has_bore(&h, "Wall") && !has_bore(&h, "Back") && !has_bore(&h, "Third"));
    }

    #[test]
    fn bridge_shows_for_counterbores_only_and_sends_a_valid_layer() {
        let mut h = hole_dialog();
        let commands = |h: &Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap());
        let set_bridge = |h: &mut Harness, text: &str| {
            if let Kind::Hole { opts, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
                opts.bridge = text.into();
            }
            h.frames(2);
        };
        h.frames(2);
        assert!(crate::scenario::rect_of("dialog:widget:Bridge").is_none(), "a simple hole has no bridge layers");
        if let Kind::Hole { kind, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
            *kind = 1;
        }
        h.frames(2);
        assert!(crate::scenario::rect_of("dialog:widget:Bridge").is_some());
        assert!(commands(&h).unwrap()[0].1.get("bridge").is_none(), "empty by default: no bridge");
        set_bridge(&mut h, "0.2 mm");
        assert_eq!(commands(&h).unwrap()[0].1["bridge"], "0.2 mm");
        for bad in ["0", "-0.2 mm", "abc"] {
            set_bridge(&mut h, bad);
            assert!(commands(&h).is_err(), "bridge {bad:?} is refused");
        }
        set_bridge(&mut h, "0.2 mm");
        if let Kind::Hole { kind, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
            *kind = 2;
        }
        h.frames(2);
        assert!(crate::scenario::rect_of("dialog:widget:Bridge").is_none(), "a countersink has no bridge layers");
        assert!(commands(&h).unwrap()[0].1.get("bridge").is_none());
    }

    #[test]
    fn head_clearance_shows_for_countersinks_only_and_sends_a_valid_length() {
        let mut h = hole_dialog();
        let commands = |h: &Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap());
        let set_hc = |h: &mut Harness, text: &str| {
            if let Kind::Hole { opts, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
                opts.head_clearance = text.into();
            }
            h.frames(2);
        };
        h.frames(2);
        assert!(crate::scenario::rect_of("dialog:widget:Head clearance").is_none(), "a simple hole has no head clearance");
        if let Kind::Hole { kind, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
            *kind = 2;
        }
        h.frames(2);
        assert!(crate::scenario::rect_of("dialog:widget:Head clearance").is_some());
        assert!(commands(&h).unwrap()[0].1.get("head_clearance").is_none(), "empty by default: no head clearance");
        set_hc(&mut h, "1.5 mm");
        assert_eq!(commands(&h).unwrap()[0].1["head_clearance"], "1.5 mm");
        set_hc(&mut h, "0 mm");
        assert_eq!(commands(&h).unwrap()[0].1["head_clearance"], "0 mm");
        for bad in ["-1 mm", "abc", "30 deg"] {
            set_hc(&mut h, bad);
            assert!(commands(&h).is_err(), "head_clearance {bad:?} is refused");
        }
        set_hc(&mut h, "1.5 mm");
        if let Kind::Hole { kind, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
            *kind = 1;
        }
        h.frames(2);
        assert!(crate::scenario::rect_of("dialog:widget:Head clearance").is_none(), "a counterbore has no head clearance");
        assert!(commands(&h).unwrap()[0].1.get("head_clearance").is_none());

        // Editing an existing countersink populates head_clearance.
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 40, "height": 20})).unwrap();
        h.app
            .run(
                "solid.hole",
                json!({
                    "position": [20, 20, 20],
                    "diameter": 6,
                    "depth": 10,
                    "type": "countersink",
                    "cs_diameter": 12,
                    "head_clearance": "2 mm",
                    "name": "CS"
                }),
            )
            .unwrap();
        let feature = h.app.session.doc.find_feature("CS").unwrap().id;
        h.app.edit_feature(feature);
        h.frames(1);
        let Some(Kind::Hole { opts, .. }) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("not the Hole window") };
        assert_eq!(opts.head_clearance, "2 mm");
        assert_eq!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1["params"]["head_clearance"], "2 mm");
    }

    /// What the dialog shows in red once the live preview has finished: its own error, else the
    /// preview's.
    fn shown(h: &mut Harness) -> Option<String> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while h.app.preview.busy {
            assert!(std::time::Instant::now() < deadline, "the preview did not finish");
            h.frames(1);
        }
        h.app.dialog.as_ref().and_then(|d| d.error.clone()).or_else(|| h.app.preview.error.clone())
    }

    fn refused(h: &mut Harness) {
        set_depth(h, "-5");
        steps(h, &[json!({"key": "Enter"})]);
        assert_eq!(h.app.dialog.as_ref().and_then(|d| d.error.as_deref()), Some("hole depth must be positive"));
    }

    #[test]
    fn a_refusal_is_shown_without_the_engine_prefix() {
        assert_eq!(
            super::shown_error("invalid parameters for `sheet.flange`: there is no sheet metal body: start one with Flange > Base"),
            "there is no sheet metal body: start one with Flange > Base"
        );
        assert_eq!(super::shown_error("hole depth must be positive"), "hole depth must be positive");
    }

    /// Create Sketch on a face that can't keep an attachment is refused and makes no sketch: the
    /// dialog then offers Use fixed plane, and only that click makes an unattached one (#16523).
    #[test]
    fn create_sketch_on_a_face_that_cannot_keep_an_attachment_waits_for_use_fixed_plane() {
        let mut h = Harness::new();
        let run = |h: &mut Harness, command: &str, params: Value| h.app.run(command, params).unwrap();
        // A coil's flat end has no history name: a coil reports no roles for the faces it sweeps.
        run(&mut h, "solid.coil", json!({"diameter":40,"revolutions":1.5,"pitch":8,"section":"square","section_size":4,"body_name":"Coil"}));
        let (index, point) = {
            let world = h.app.session.world_state().unwrap();
            let face = world.body("Coil").unwrap().body.faces(0.01).unwrap().into_iter().find(|face| face.plane_normal.is_some()).unwrap();
            (face.index, face.centroid)
        };
        let before = h.app.session.doc.to_json();
        let sel = Sel::Face { body: "Coil".into(), index, point };
        let error = start_sketch(&mut h.app, &sel).unwrap_err();
        assert!(error.contains("fixed"), "{error}");
        assert_eq!(h.app.session.doc.to_json(), before, "no sketch is made until the user chooses a fixed plane");
    }

    #[test]
    fn the_error_stays_while_the_inputs_do() {
        let mut h = hole_dialog();
        refused(&mut h);
        h.frames(10);
        assert_eq!(shown(&mut h).as_deref(), Some("hole depth must be positive"));
    }

    #[test]
    fn a_value_fixed_in_the_dialog_clears_it() {
        let mut h = hole_dialog();
        refused(&mut h);
        set_depth(&mut h, "5");
        h.frames(2);
        assert_eq!(shown(&mut h), None);
    }

    /// The canvas value box and the arrows change the dialog before `show` runs in a frame.
    #[test]
    fn a_value_fixed_outside_the_dialog_clears_it() {
        let mut h = hole_dialog();
        refused(&mut h);
        if let Some(Kind::Hole { depth, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *depth = "5 mm".into();
        }
        h.frames(2);
        assert_eq!(shown(&mut h), None);
    }

    #[test]
    fn a_refusal_for_a_missing_pick_clears_once_it_is_picked() {
        let mut h = Harness::new();
        steps(
            &mut h,
            &[
                json!({"call": "engine.execute", "params": {"command": "solid.box", "params": {"length": 50, "width": 30, "height": 20}}}),
                json!({"call": "ui.view", "params": {"view": "iso"}}),
                json!({"start": "solid.hole"}),
                json!({"key": "Enter"}),
            ],
        );
        let error = h.app.dialog.as_ref().and_then(|d| d.error.clone());
        assert!(error.as_deref().is_some_and(|e| e.contains("first")), "{error:?}");
        steps(&mut h, &[json!({"click": {"world": [25, 15, 20]}})]);
        h.frames(2);
        assert_eq!(shown(&mut h), None);
    }

    /// A parameter the depth names changes the design, not the dialog's commands.
    #[test]
    fn a_parameter_the_inputs_use_clears_it() {
        let mut h = hole_dialog();
        let add = json!({"command": "parameters.add", "params": {"name": "dep", "expression": "-5 mm"}});
        steps(&mut h, &[json!({"call": "engine.execute", "params": add})]);
        set_depth(&mut h, "dep");
        steps(&mut h, &[json!({"key": "Enter"})]);
        assert!(h.app.dialog.as_ref().and_then(|d| d.error.as_deref()).is_some_and(|e| e.contains("depth")));
        let change = json!({"command": "parameters.change", "params": {"name": "dep", "expression": "5 mm"}});
        steps(&mut h, &[json!({"call": "engine.execute", "params": change})]);
        h.frames(2);
        assert_eq!(shown(&mut h), None);
    }

    /// Picks changed some other way than a click (a box selection, a cleared chip) are seen too,
    /// and the dialog then says what the inputs lack now.
    #[test]
    fn a_pick_changed_outside_the_dialog_shows_what_is_missing_now() {
        let mut h = hole_dialog();
        refused(&mut h);
        if let Some(input) = h.app.dialog.as_mut().and_then(|d| d.inputs.first_mut()) {
            input.items.clear();
        }
        h.frames(2);
        let error = h.app.dialog.as_ref().and_then(|d| d.error.clone());
        assert!(error.as_deref().is_some_and(|e| e.contains("first")), "{error:?}");
    }

    /// Editing an existing hole: the refusal clears, and OK then edits that hole.
    #[test]
    fn editing_a_hole_clears_it_and_keeps_the_feature() {
        let mut h = Harness::new();
        let hole = json!({"command": "solid.hole", "params": {"position": [25, 15, 20], "diameter": "5 mm", "depth": "10 mm", "name": "Bore"}});
        steps(
            &mut h,
            &[
                json!({"call": "engine.execute", "params": {"command": "solid.box", "params": {"length": 50, "width": 30, "height": 20}}}),
                json!({"call": "engine.execute", "params": hole}),
                json!({"call": "ui.view", "params": {"view": "iso"}}),
                json!({"call": "ui.editFeature", "params": {"feature": "Bore"}}),
            ],
        );
        let features = h.app.session.doc.features.len();
        refused(&mut h);
        assert!(h.app.dialog.as_ref().is_some_and(|d| d.editing.is_some()));
        set_depth(&mut h, "5");
        h.frames(2);
        assert_eq!(shown(&mut h), None);
        steps(&mut h, &[json!({"key": "Enter"})]);
        assert!(h.app.dialog.is_none());
        assert_eq!(h.app.session.doc.features.len(), features);
        let bore = h.app.session.execute("timeline.inspect", &json!({"feature": "Bore"})).unwrap();
        assert!(bore.to_string().contains("\"depth\":\"5\""), "{bore}");
    }

    /// After a parameter moves the drilled face, Edit Hole seeds the face where the hole is
    /// now — not the stored raw position above or inside the body (#10689).
    #[test]
    fn editing_a_hole_after_its_face_moves_seeds_the_face() {
        let mut h = Harness::new();
        steps(
            &mut h,
            &[
                json!({"call": "engine.execute", "params": {"command": "parameters.add", "params": {"name": "t", "expression": "10 mm"}}}),
                json!({"call": "engine.execute", "params": {"command": "solid.box", "params": {"name": "Base", "body_name": "Base", "length": 40, "width": 30, "height": "t"}}}),
                json!({"call": "engine.execute", "params": {"command": "solid.hole", "params": {"name": "Hole1", "position": [30, 15, 10], "diameter": 5, "depth": 4}}}),
                json!({"call": "engine.execute", "params": {"command": "parameters.change", "params": {"name": "t", "expression": "8 mm"}}}),
                json!({"call": "ui.editFeature", "params": {"feature": "Hole1"}}),
            ],
        );
        assert!(h.app.dialog.as_ref().is_some_and(|d| d.editing.is_some()));
        let face = h.app.dialog.as_ref().and_then(|d| d.inputs.first()).and_then(|i| i.items.first());
        let Some(Sel::Face { point, body, .. }) = face else {
            panic!("Edit Hole seeds a face pick, got {face:?}");
        };
        assert!(!body.is_empty(), "the face has a body name");
        assert!((point.z - 8.0).abs() < 1e-3, "seeded on the face at z=8, got {point:?}");
        h.frames(2);
        assert_eq!(shown(&mut h), None, "no off-face refusal");
        if let Some(Kind::Hole { diameter, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *diameter = "6 mm".into();
        }
        h.frames(2);
        assert_eq!(shown(&mut h), None);
        steps(&mut h, &[json!({"key": "Enter"})]);
        assert!(h.app.dialog.is_none());
        let vol = h.app.session.execute("inspect.measure", &json!({})).unwrap();
        let volume = vol["total"]["volume_mm3"].as_f64().expect("volume");
        assert!((volume - 9486.90).abs() < 0.1, "Ø6 hole on the moved face: {volume}");
    }

    #[test]
    fn editing_a_hole_keeps_its_explicit_start_in_the_air() {
        let mut h = Harness::new();
        steps(
            &mut h,
            &[
                json!({"call": "engine.execute", "params": {"command": "solid.box", "params": {"length": 40, "width": 30, "height": 10}}}),
                json!({"call": "engine.execute", "params": {
                    "command": "solid.hole", "params": {"name": "Bore", "position": [20, 15, 16],
                    "from_position": true, "direction": [0, 0, -1], "diameter": 4, "depth": 8}
                }}),
                json!({"call": "ui.editFeature", "params": {"feature": "Bore"}}),
            ],
        );
        set_depth(&mut h, "9");
        h.frames(2);
        assert_eq!(shown(&mut h), None);
        steps(&mut h, &[json!({"key": "Enter"})]);
        assert!(h.app.dialog.is_none());
        let cut = 3.0 * std::f64::consts::PI * 2.0_f64.det_powi(2);
        let vol = h.app.session.execute("inspect.measure", &json!({})).unwrap();
        let volume = vol["total"]["volume_mm3"].as_f64().expect("volume");
        assert!((volume - (12_000.0 - cut)).abs() < 1e-3, "bore cuts 3 mm into the plate: {volume}");
    }
}

/// Whether two picks are the same face of the same body (wherever on it they were made).
fn same_face(a: &Sel, b: &Sel) -> bool {
    matches!((a, b), (Sel::Face { body: ba, index: ia, .. }, Sel::Face { body: bb, index: ib, .. }) if ba == bb && ia == ib)
}

/// Split Body's other surface bodies and upstream features, each whole (#13303), into `p`'s
/// `tool_bodies` and `tool_body_features`: a body, a face picked on one, or an upstream feature.
/// `tool` is the splitting tool's own body (when present), which is left out of `tool_bodies`.
fn put_split_tool_bodies(d: &Dialog, tool: &str, first_feature: Option<u64>, p: &mut Value) -> Result<(), String> {
    let others = d.inputs.iter().find(|inp| inp.label == SPLIT_TOOL_BODIES).map(|inp| inp.items.as_slice()).unwrap_or_default();
    let mut names: Vec<&str> = Vec::new();
    let mut features: Vec<u64> = first_feature.into_iter().collect();
    for sel in others {
        match sel {
            Sel::Body { name } => {
                if name != tool && !names.contains(&name.as_str()) {
                    names.push(name.as_str());
                }
            }
            Sel::Face { body: o, .. } => {
                if o != tool && !names.contains(&o.as_str()) {
                    names.push(o.as_str());
                }
            }
            Sel::Feature { id } => {
                if !features.contains(id) {
                    features.push(*id);
                }
            }
            _ => return Err("pick the other surface bodies".into()),
        }
    }
    if !names.is_empty() {
        p["tool_bodies"] = json!(names);
    }
    if !features.is_empty() {
        p["tool_body_features"] = json!(features);
    }
    Ok(())
}

/// Why Split Body's tool refuses body `name` picked whole: the body it splits, or a solid (a
/// solid cuts only by a picked face of it). `None` for another surface body.
fn split_tool_body_refusal(s: &Session, inputs: &[SelInput], name: &str) -> Option<String> {
    let splits = inputs.first().and_then(|inp| inp.items.first()).is_some_and(|sel| matches!(sel, Sel::Body { name: b } if b == name));
    if splits {
        return Some(tr!("ui.split_body.tool_body_itself").to_string());
    }
    let world = crate::open_meshing::session_world(s);
    let solid = world.body(name).is_some_and(|b| !b.body.is_surface());
    solid.then(|| tr!("ui.split_body.tool_body_solid", body = name))
}

/// A point on surface body `b`'s first face, by which `solid.split_body` finds a whole surface
/// body picked as Split Body's tool: the face's centroid brought onto the face, else a corner of
/// the body. Both are read exactly, not from the display mesh.
fn split_tool_body_point(b: &solidcraft_engine::doc::ModelBody) -> Option<Vec3> {
    let reach = b.body.size().max(1e-6);
    let on_face = solidcraft_engine::doc::face_anchor::face_centroid(b, &[0]).and_then(|c| b.body.point_lies_on_face(0, c, reach).ok().flatten());
    on_face.or_else(|| (0..b.body.vertex_count()).find_map(|v| b.body.vertex_point(v)))
}

/// Where a face was picked.
fn face_point(x: &Sel) -> Option<Value> {
    if let Sel::Face { point, .. } = x { Some(pt(*point)) } else { None }
}

#[cfg(test)]
mod right_click_tests {
    //! A right-click in the viewport confirms a dialog's input, and on the last one runs OK (#6159).

    use super::*;
    use crate::scenario::Harness;

    /// A box in the iso view, and Mirror (Objects, then Mirror Plane) open with nothing picked.
    fn mirror() -> Harness {
        let mut h = Harness::new();
        h.app.preferences.right_click_confirms = true;
        for s in [
            json!({"call": "engine.execute", "params": {"command": "solid.box", "params": {"length": 50, "width": 30, "height": 20}}}),
            json!({"call": "ui.view", "params": {"view": "iso"}}),
            json!({"start": "solid.mirror"}),
        ] {
            h.step(&s).unwrap();
        }
        assert!(h.app.dialog.as_ref().is_some_and(|d| matches!(d.kind, Kind::Mirror) && d.active == 0));
        h
    }

    fn right_click(h: &mut Harness, at: Value) {
        h.step(&json!({"click": at, "button": "right"})).unwrap();
        h.frames(2);
    }

    fn active(h: &Harness) -> Option<usize> {
        h.app.dialog.as_ref().map(|d| d.active)
    }

    fn hint(h: &Harness) -> Option<String> {
        h.app.status.as_ref().filter(|s| !s.2).map(|s| s.0.clone())
    }

    /// A right drag in empty space of the viewport.
    fn right_drag(h: &mut Harness) {
        let r = h.app.viewport.rect.unwrap();
        let (a, b) = (r.left_top() + egui::vec2(40.0, 40.0), r.left_top() + egui::vec2(140.0, 90.0));
        h.call("ui.drag", json!({"x0": a.x, "y0": a.y, "x1": b.x, "y1": b.y, "button": "right", "steps": 8}));
        h.frames(2);
    }

    #[test]
    fn a_right_click_goes_on_to_the_next_input_then_runs_ok() {
        let mut h = mirror();
        let features = h.app.session.doc.features.len();
        // Nothing picked: it stays, and says what to pick.
        right_click(&mut h, json!({"world": [25, 15, 20]}));
        assert_eq!(active(&h), Some(0));
        assert_eq!(hint(&h).as_deref(), Some("Select Objects first"));
        // The body picked (a list: picking doesn't move on): the right-click does.
        h.step(&json!({"click": {"world": [25, 15, 20]}})).unwrap();
        assert_eq!(h.app.dialog.as_ref().map(|d| d.inputs[0].items.len()), Some(1));
        assert_eq!(active(&h), Some(0));
        right_click(&mut h, json!({"world": [25, 15, 20]}));
        assert_eq!(active(&h), Some(1), "on to Mirror Plane");
        assert!(hint(&h).is_none(), "the hint about Objects is gone");
        // The plane is needed: no OK without it.
        right_click(&mut h, json!({"world": [25, 15, 20]}));
        assert_eq!(active(&h), Some(1));
        assert_eq!(hint(&h).as_deref(), Some("Select Mirror Plane first"));
        assert_eq!(h.app.session.doc.features.len(), features);
        // The last input filled: OK.
        h.step(&json!({"click": {"world": [50, 15, 10]}})).unwrap();
        right_click(&mut h, json!({"world": [25, 15, 20]}));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while h.app.dialog.is_some() {
            assert!(std::time::Instant::now() < deadline, "OK did not finish: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
            h.frames(1);
        }
        assert_eq!(h.app.session.doc.features.len(), features + 1, "the mirror is made");
        assert!(hint(&h).is_none(), "and the hint about the plane is gone");
        assert!(h.app.viewport.context_menu.is_none());
    }

    #[test]
    fn with_every_input_filled_a_right_click_runs_ok() {
        let mut h = mirror();
        h.step(&json!({"click": {"world": [25, 15, 20]}})).unwrap();
        // The plane picked into the second input, then the first made active again.
        h.app.dialog.as_mut().unwrap().active = 1;
        h.step(&json!({"click": {"world": [50, 15, 10]}})).unwrap();
        let d = h.app.dialog.as_mut().unwrap();
        d.active = 0;
        assert!(!d.inputs[0].items.is_empty() && !d.inputs[1].items.is_empty());
        // Both filled, from the first: OK straight away (no empty input to go to).
        right_click(&mut h, json!({"world": [25, 15, 20]}));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while h.app.dialog.is_some() {
            assert!(std::time::Instant::now() < deadline, "OK did not finish");
            h.frames(1);
        }
    }

    #[test]
    fn a_right_click_confirms_a_primitive_coil_without_picks() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.right_click_confirms = true;
        h.app.start("solid.coil");
        h.frames(2);
        assert!(h.app.dialog.as_ref().unwrap().inputs.iter().all(|input| input.items.is_empty()));
        right_click(&mut h, json!({"world": [-30, -30, 0]}));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while let Some(dialog) = &h.app.dialog {
            assert!(std::time::Instant::now() < deadline, "right click did not run OK: {:?}", dialog.error);
            h.frames(1);
        }
        assert!(h.app.session.doc.features.iter().any(|f| matches!(f.kind, FeatureKind::Coil { sketch: None, .. })));
    }

    #[test]
    fn a_typed_value_is_taken_by_the_right_click_ok() {
        // Extrude a rectangle: the value box has the keyboard, "25 mm" is typed without Enter,
        // and a right-click in the view runs OK with it.
        let mut h = Harness::new();
        h.app.preferences.right_click_confirms = true;
        for s in [
            json!({"call": "engine.execute", "params": {"command": "sketch.create", "params": {"plane": "XY"}}}),
            json!({"call": "engine.execute", "params": {"command": "sketch.rectangle.two_point", "params": {"p0": [0, 0], "p1": [40, 20]}}}),
            json!({"call": "engine.execute", "params": {"command": "sketch.finish", "params": {}}}),
            json!({"call": "ui.view", "params": {"view": "iso"}}),
            json!({"start": "solid.extrude"}),
        ] {
            h.step(&s).unwrap();
        }
        h.frames(2);
        assert!(h.app.dialog.as_ref().is_some_and(|d| d.inputs.first().is_some_and(|i| !i.items.is_empty())), "the profile is picked");
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": "25 mm"})).unwrap();
        right_click(&mut h, json!({"world": [-30, -30, 0]}));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while h.app.dialog.is_some() {
            assert!(std::time::Instant::now() < deadline, "OK did not finish: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
            h.frames(1);
        }
        let bounds = h.app.session.world_state().unwrap().bodies.first().map(|b| b.mesh().bounds());
        assert_eq!(bounds.map(|b| b.max.z - b.min.z), Some(25.0), "extruded by the typed value");
    }

    #[test]
    fn a_key_bound_to_dialog_ok_runs_ok_and_says_so_with_no_dialog() {
        let mut h = Harness::new();
        crate::keymap::bind(&mut h.app, "ui.dialog_ok", "F9", false).unwrap();
        h.step(&json!({"key": "F9"})).unwrap();
        assert_eq!(h.app.status.as_ref().map(|(text, _, _)| text.as_str()), Some(tr!(h.app, "ui.dialog_ok_none")));
        let mut h = mirror();
        h.app.preferences.right_click_confirms = false;
        let bound = h.call("ui.shortcut", json!({"command": "ui.dialog_ok", "key": "F9"}));
        assert_eq!(bound["result"]["key"], "F9", "the control channel binds Dialog OK: {bound}");
        h.step(&json!({"click": {"world": [25, 15, 20]}})).unwrap();
        h.app.dialog.as_mut().unwrap().active = 1;
        h.step(&json!({"click": {"world": [50, 15, 10]}})).unwrap();
        assert!(h.app.dialog.as_ref().is_some_and(|d| d.inputs.iter().all(|i| !i.items.is_empty())));
        let features = h.app.session.doc.features.len();
        h.step(&json!({"key": "F9"})).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while h.app.dialog.is_some() {
            assert!(std::time::Instant::now() < deadline, "OK did not finish: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
            h.frames(1);
        }
        assert_eq!(h.app.session.doc.features.len(), features + 1, "the key made the Mirror feature");
    }

    #[test]
    fn with_the_preference_off_a_right_click_leaves_the_dialog_alone() {
        let mut h = mirror();
        h.app.preferences.right_click_confirms = false;
        h.step(&json!({"click": {"world": [25, 15, 20]}})).unwrap();
        right_click(&mut h, json!({"world": [25, 15, 20]}));
        assert_eq!(active(&h), Some(0));
        assert!(hint(&h).is_none());
        assert!(h.app.viewport.context_menu.is_none(), "no menu over a dialog");
    }

    #[test]
    fn a_right_drag_is_not_a_confirmation() {
        for gestures in [false, true] {
            let mut h = mirror();
            if gestures {
                h.app.preferences.nav = crate::mouse_gesture::MOUSE_MODE.into();
                h.app.preferences.mouse_gestures.enabled = true;
            }
            h.step(&json!({"click": {"world": [25, 15, 20]}})).unwrap();
            right_drag(&mut h);
            assert_eq!(active(&h), Some(0), "gestures {gestures}");
            assert!(h.app.dialog.as_ref().is_some_and(|d| !d.confirm));
        }
    }

    #[test]
    fn without_a_dialog_a_right_click_opens_the_menu() {
        let mut h = mirror();
        cancel(&mut h.app);
        h.frames(2);
        right_click(&mut h, json!({"world": [25, 15, 20]}));
        assert!(h.app.viewport.context_menu.is_some());
        assert!(hint(&h).is_none());
    }
}

#[cfg(test)]
mod awaiting_selection_tests {
    use super::{awaiting_selection, missing_pick, reveal_refusal};

    #[test]
    fn missing_selection_messages_are_guidance_and_real_failures_are_not() {
        for guidance in [
            "Select the curves to offset first",
            "Select the mirror line",
            "select the corner to cut first",
            "select the corners to round first",
            "select corner points, or the lines that meet at the corners",
        ] {
            assert!(awaiting_selection(guidance), "{guidance}");
        }
        for failure in ["Offset distance must be positive", "the sketch has no curves", "Selection is not on this sketch", "", "sel"] {
            assert!(!awaiting_selection(failure), "{failure}");
            assert!(!missing_pick(failure), "{failure}");
        }
        assert!(missing_pick("pick an axis") && missing_pick("select a plane first") && !missing_pick("pickle"));
    }

    /// Plane at Angle's OK with nothing picked says what to pick, without the red error and its
    /// Create Issue button that made people file it as a bug (#3292, #3773).
    #[test]
    fn a_missing_pick_is_guidance_without_an_issue_button() {
        let mut h = crate::scenario::Harness::new();
        h.step(&serde_json::json!({"start":"construct.plane.at_angle"})).unwrap();
        h.frames(2);
        h.step(&serde_json::json!({"key":"Enter"})).unwrap();
        h.frames(2);
        let d = h.app.dialog.as_ref().expect("the dialog stays open");
        assert_eq!(d.error.as_deref(), Some("select a plane first"));
        assert!(crate::scenario::handle_at("dialog:create_issue").is_none(), "no Create Issue for a missing pick");
    }

    /// A long refusal sits under the fold of a dialog its fields fill, so only its first line
    /// showed, or none, and no Create Issue (#8454). The dialog scrolls it into view once: a
    /// refusal on OK at once, a preview's once no field is typed in.
    #[test]
    fn a_long_refusal_scrolls_into_view_with_its_issue_button() {
        let reason = "boolean Cut: the operation failed: no result; the operation failed: not supported yet: the exact fallback for \
                      where the bodies meet (faces that touch, or cross at a shallow angle) takes planar faces only, and the target \
                      has 24 curved faces (cylinder, torus) and the tool has 8 curved faces (cylinder); "
            .repeat(3);
        let mut h = crate::scenario::Harness::new();
        h.step(&serde_json::json!({"start":"solid.extrude"})).unwrap();
        h.frames(2);
        let field = crate::scenario::rect_of("dialog:control:Distance").expect("the Distance field").center();
        h.step(&serde_json::json!({"click": [field.x, field.y]})).unwrap();
        if let Some(d) = h.app.dialog.as_mut() {
            d.error = Some(reason.clone());
        }
        // The scroll is animated.
        h.frames(30);
        let viewport = crate::scenario::rect_of("dialog:body:viewport").expect("the dialog's fields");
        let issue = crate::scenario::handle_at("dialog:create_issue").expect("Create Issue");
        let error = crate::scenario::rect_of("dialog:report:error").expect("the refusal");
        assert!(viewport.contains(issue) && viewport.contains_rect(error), "{error:?} and Create Issue at {issue:?} in {viewport:?}");
        assert!(reveal_refusal(true, true, None, &reason), "a refusal on OK, while a field is typed in");
        assert!(!reveal_refusal(false, true, None, &reason), "a preview's error waits while a field is typed in");
        assert!(reveal_refusal(false, false, None, &reason), "and shows once no field is");
        assert!(!reveal_refusal(true, false, Some(&reason), &reason), "once: the user may scroll away from it");
    }

    /// A missing-pick hint reads in the user's language: the dialogs return it as English text,
    /// and the dialog translates it as it shows it.
    #[test]
    fn missing_pick_hints_read_in_the_users_language() {
        for (command, english) in [
            ("solid.move", "select bodies first"),
            ("sheet.flange", "select a profile, edges or sketch lines first"),
            ("plastic.lip", "select the rim face first"),
        ] {
            let mut h = crate::scenario::Harness::new();
            h.step(&serde_json::json!({"start":command})).unwrap();
            h.frames(2);
            h.step(&serde_json::json!({"key":"Enter"})).unwrap();
            h.frames(2);
            assert_eq!(h.app.dialog.as_ref().and_then(|d| d.error.as_deref()), Some(english), "{command}");
            let _japanese = solidcraft_ui_text::scope("ja");
            let shown = super::shown_error(english);
            assert!(shown != english && !shown.is_ascii(), "{command} shows {shown:?}");
        }
    }
}

#[cfg(test)]
mod extrude_mixed_pick_tests {
    //! An extrude of a profile and a body face picked together (#3926).

    use super::*;
    use crate::scenario::Harness;

    /// A 20 x 20 x 10 box and a sketch rectangle at its top covering half of it. With the profile
    /// and the top face under it picked, OK extrudes the face (the whole top) and the profile.
    #[test]
    fn a_face_under_a_picked_profile_is_still_extruded() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,0]})).unwrap();
        h.app.run("sketch.create", json!({"plane":{"origin":[0,0,10],"x_dir":[1,0,0],"y_dir":[0,1,0]}})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,20]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("select.clear", json!({})).unwrap();
        // The new sketch's profile is taken at once.
        h.step(&json!({"start":"solid.extrude"})).unwrap();
        h.frames(2);
        let st = crate::open_meshing::session_world(&h.app.session);
        let box_body = &st.bodies[0];
        let top = (0..64)
            .find(|i| box_body.body.planar_face(*i).is_some_and(|p| p.normal().z > 0.99 && (p.origin.z - 10.0).abs() < 1e-9))
            .expect("the box's top face");
        let face = Sel::Face { body: box_body.name.clone(), index: top, point: Vec3::new(5.0, 10.0, 10.0) };
        let Some(d) = h.app.dialog.as_mut() else { panic!("the extrude dialog") };
        assert_eq!(d.inputs[0].items.len(), 1, "the profile is picked");
        d.inputs[0].items.push(face);
        if let Kind::Extrude { distance, operation, auto_op, .. } = &mut d.kind {
            *distance = "10 mm".into();
            *operation = 1;
            *auto_op = false;
        }
        h.frames(2);
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(h.app.dialog.is_none(), "OK: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let st = crate::open_meshing::session_world(&h.app.session);
        let volume: f64 = st.bodies.iter().map(|b| solidcraft_engine::doc::kernel::measure(&b.body).unwrap().volume).sum();
        assert!((volume - 8000.0).abs() < 1e-6, "the box grown to 20 mm: {volume}");
    }
}

#[cfg(test)]
mod extrude_shift_enter_tests {
    //! Shift+Enter in an Extrude makes a new body (#18455).

    use super::*;
    use crate::scenario::Harness;

    /// A box with a rectangle sketched on its top, the Extrude open with Join chosen by hand.
    fn joined_extrude() -> Harness {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,0]})).unwrap();
        h.app.run("sketch.create", json!({"plane":{"origin":[0,0,10],"x_dir":[1,0,0],"y_dir":[0,1,0]}})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[5,5],"p1":[10,10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("select.clear", json!({})).unwrap();
        h.step(&json!({"start":"solid.extrude"})).unwrap();
        h.frames(2);
        let Some(d) = h.app.dialog.as_mut() else { panic!("the extrude dialog") };
        if let Kind::Extrude { distance, operation, auto_op, .. } = &mut d.kind {
            *distance = "5 mm".into();
            *operation = 1;
            *auto_op = false;
        }
        h.frames(2);
        h
    }

    #[test]
    fn shift_enter_makes_the_extrude_a_new_body_and_enter_alone_keeps_the_operation() {
        let mut h = joined_extrude();
        h.step(&json!({"key":"Enter","shift":true})).unwrap();
        assert!(h.app.dialog.is_none(), "OK: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        assert_eq!(crate::open_meshing::session_world(&h.app.session).bodies.len(), 2, "a second body");

        let mut h = joined_extrude();
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(h.app.dialog.is_none());
        assert_eq!(crate::open_meshing::session_world(&h.app.session).bodies.len(), 1, "joined to the box");
    }
}

#[cfg(test)]
mod shell_body_tests {
    //! The Shell dialog says whose face it removes (#4555), and takes a body from the Browser (#794).

    use super::*;
    use crate::scenario::Harness;

    /// Two boxes stacked flush: the upper one's bottom face lies in the lower one's top. Picked
    /// from below with the lower box hidden, the face is the upper box's, and the dialog says so.
    #[test]
    fn a_face_flush_with_another_body_is_shelled_on_its_own_body() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":20,"width":20,"height":20,"corner":[0,0,0]})).unwrap();
        h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,20],"operation":"new"})).unwrap();
        let st = crate::open_meshing::session_world(&h.app.session);
        let (lower, upper) = (st.bodies[0].name.to_string(), st.bodies[1].name.to_string());
        h.app.run("browser.visibility", json!({"visible":false,"items":[lower]})).unwrap();
        h.step(&json!({"call":"ui.view","params":{"view":"bottom"}})).unwrap();
        h.settle();
        h.step(&json!({"start":"solid.shell"})).unwrap();
        h.step(&json!({"click":{"world":[10,10,20]}})).unwrap();
        h.frames(2);
        let d = h.app.dialog.as_ref().expect("the shell dialog");
        let commands = dialog_commands(&h.app, d).unwrap();
        let (cmd, p) = commands.first().unwrap();
        assert_eq!(cmd, "solid.shell");
        assert_eq!(p["body"], json!(upper), "{p}");
    }

    /// #794: a body clicked in the Browser fills Faces/Body, and OK builds a closed hollow
    /// (`faces: []` with that body) instead of leaving the field on Select.
    #[test]
    fn a_body_clicked_in_the_browser_fills_shell_for_a_closed_hollow() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":20,"width":20,"height":20,"corner":[0,0,0]})).unwrap();
        let name = crate::open_meshing::session_world(&h.app.session).bodies[0].name.to_string();
        h.step(&json!({"start":"solid.shell"})).unwrap();
        h.frames(2);
        let before = h.app.dialog.as_ref().expect("Shell is open");
        assert!(before.inputs[0].items.is_empty(), "Faces/Body starts empty");
        assert!(before.inputs[0].accept & BODIES != 0, "Shell accepts bodies");
        h.step(&json!({"click":{"browser": name}})).unwrap();
        h.frames(2);
        let d = h.app.dialog.as_ref().expect("Shell stays open");
        assert_eq!(d.inputs[0].items, vec![Sel::Body { name: name.clone() }], "the Browser body fills Faces/Body");
        assert_eq!(d.shell_faces(&h.app.session), None, "a body alone does not expand to an empty face chain");
        assert_eq!(d.highlighted(&h.app.session), vec![Sel::Body { name: name.clone() }], "the body stays highlighted");
        let commands = dialog_commands(&h.app, d).unwrap();
        let (cmd, p) = commands.first().unwrap();
        assert_eq!(cmd, "solid.shell");
        assert_eq!(p["faces"], json!([]), "no faces: a closed hollow");
        assert_eq!(p["body"], json!(name), "{p}");
    }

    /// A face of one body with another body clicked in the Browser is refused, not sent with the
    /// wrong body.
    #[test]
    fn faces_on_another_body_than_the_browser_pick_are_refused() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,0]})).unwrap();
        h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[50,0,0],"operation":"new"})).unwrap();
        let st = crate::open_meshing::session_world(&h.app.session);
        let other = st.bodies[1].name.to_string();
        h.step(&json!({"call":"ui.view","params":{"view":"top"}})).unwrap();
        h.settle();
        h.step(&json!({"start":"solid.shell"})).unwrap();
        h.step(&json!({"click":{"world":[10,10,10]}})).unwrap();
        h.frames(2);
        let d = h.app.dialog.as_mut().expect("the shell dialog");
        assert!(matches!(d.inputs[0].items.as_slice(), [Sel::Face { .. }]), "the top face of the first box is picked");
        assert!(dialog_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_ok());
        h.app.dialog.as_mut().unwrap().inputs[0].items.push(Sel::Body { name: other });
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(dialog_commands(&h.app, d).err().as_deref(), Some("the faces are on a different body than the one picked"));
    }

    /// A body selected before Shell starts is taken the same way as a Browser click (#794).
    #[test]
    fn a_preselected_body_fills_shell_for_a_closed_hollow() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":40,"width":30,"height":12.5})).unwrap();
        let name = crate::open_meshing::session_world(&h.app.session).bodies[0].name.to_string();
        h.app.run("select.set", json!({"items":[{"type":"body","name": name}]})).unwrap();
        h.app.start("solid.shell");
        h.frames(2);
        let d = h.app.dialog.as_ref().expect("Shell opens");
        assert_eq!(d.inputs[0].items, vec![Sel::Body { name: name.clone() }]);
        let (_, p) = dialog_commands(&h.app, d).unwrap().into_iter().next().unwrap();
        assert_eq!(p["faces"], json!([]));
        assert_eq!(p["body"], json!(name));
    }
}

#[cfg(test)]
mod shell_thickness_tests {
    //! Shell with its Thickness box emptied (#960).

    use super::*;
    use crate::scenario::Harness;

    #[test]
    fn an_empty_thickness_makes_no_command() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,0]})).unwrap();
        h.step(&json!({"call":"ui.view","params":{"view":"top"}})).unwrap();
        h.settle();
        h.step(&json!({"start":"solid.shell"})).unwrap();
        h.step(&json!({"click":{"world":[10,10,10]}})).unwrap();
        h.frames(2);
        let d = h.app.dialog.as_ref().expect("the shell dialog");
        assert_eq!(d.inputs[0].items.len(), 1, "the top face is picked");
        assert!(dialog_commands(&h.app, d).is_ok(), "2 mm by default");
        if let Some(Dialog { kind: Kind::Shell { thickness }, .. }) = h.app.dialog.as_mut() {
            thickness.clear();
        }
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(dialog_commands(&h.app, d).err().as_deref(), Some("enter the thickness"));
    }
}

#[cfg(test)]
mod construct_ask_tests {
    //! The toolbar CONSTRUCT commands ask for their picks (#204): none runs with empty
    //! params, and a pre-selected face fills the pick so Create just works.

    use super::*;
    use crate::scenario::Harness;

    const CONSTRUCT_PICK_COMMANDS: &[&str] = &[
        "construct.axis.through_cylinder",
        "construct.axis.normal_to_face",
        "construct.axis.two_planes",
        "construct.axis.two_points",
        "construct.axis.edge",
        "construct.point.vertex",
        "construct.point.two_edges",
        "construct.point.three_planes",
        "construct.point.center",
        "construct.point.edge_plane",
        "construct.point.along_path",
        "construct.point.average",
        "construct.plane.axis_point",
        "construct.plane.two_edges",
        "construct.plane.three_points",
        "construct.plane.tangent",
        "construct.plane.perpendicular",
    ];

    /// A 20 mm cylinder, 20 mm tall, at the origin: the #204 repro design.
    fn cylinder(h: &mut Harness) {
        h.step(&json!({"call": "engine.execute", "params": {"command": "solid.cylinder", "params": {"diameter": 20, "height": 20}}})).unwrap();
        h.step(&json!({"call": "ui.view", "params": {"view": "iso"}})).unwrap();
    }

    fn status_error(app: &SolveApp) -> Option<String> {
        app.status.as_ref().filter(|(_, _, error)| *error).map(|(message, ..)| message.clone())
    }

    #[test]
    fn every_construct_command_opens_a_dialog_instead_of_running_empty() {
        for id in CONSTRUCT_PICK_COMMANDS {
            let mut h = Harness::new();
            cylinder(&mut h);
            h.step(&json!({"start": id})).unwrap();
            h.frames(2);
            assert!(h.app.dialog.is_some(), "{id} must open a dialog, not run with empty params");
            assert!(status_error(&h.app).is_none(), "{id}: {:?}", status_error(&h.app));
        }
    }

    #[test]
    fn axis_through_cylinder_uses_the_preselected_face() {
        let mut h = Harness::new();
        cylinder(&mut h);
        h.step(&json!({"click": {"world": [10, 0, 10]}})).unwrap(); // the outer cylindrical face
        h.step(&json!({"start": "construct.axis.through_cylinder"})).unwrap();
        h.frames(2);
        let d = h.app.dialog.as_ref().expect("the dialog opens");
        assert_eq!(d.inputs[0].items.len(), 1, "the pre-selected face fills the Face input");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert!(h.app.dialog.is_none(), "Create closes the dialog: {:?}", status_error(&h.app));
        assert!(status_error(&h.app).is_none(), "{:?}", status_error(&h.app));
        let axes = solidcraft_engine::view::construction_axes(&h.app.session);
        assert!(axes.iter().any(|(_, _, _, dir)| dir.z.abs() > 1.0 - 1e-6), "an axis along the cylinder: {axes:?}");
    }

    #[test]
    fn tangent_plane_uses_the_preselected_face() {
        let mut h = Harness::new();
        cylinder(&mut h);
        h.step(&json!({"click": {"world": [10, 0, 10]}})).unwrap(); // the outer cylindrical face
        h.step(&json!({"start": "construct.plane.tangent"})).unwrap();
        h.frames(2);
        let d = h.app.dialog.as_ref().expect("the dialog opens");
        assert_eq!(d.inputs[0].items.len(), 1, "the pre-selected face fills the Face input");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert!(h.app.dialog.is_none(), "Create closes the dialog: {:?}", status_error(&h.app));
        assert!(status_error(&h.app).is_none(), "{:?}", status_error(&h.app));
        assert!(!solidcraft_engine::view::construction_planes(&h.app.session).is_empty(), "the tangent plane is created");
    }

    /// #8822: a reference plane and an angle place the tangent plane, and editing it brings both back.
    #[test]
    fn tangent_plane_lines_up_with_a_reference_plane() {
        let mut h = Harness::new();
        cylinder(&mut h);
        h.step(&json!({"click": {"world": [10, 0, 10]}})).unwrap(); // the outer cylindrical face
        h.step(&json!({"start": "construct.plane.tangent"})).unwrap();
        h.frames(2);
        let d = h.app.dialog.as_mut().expect("the dialog opens");
        assert_eq!(d.inputs.iter().map(|i| i.label).collect::<Vec<_>>(), ["Face", "Reference plane", "At point"]);
        d.inputs[1].items = vec![Sel::Plane { name: "XZ".into(), feature: None }];
        if let Kind::TangentPlane { angle } = &mut d.kind {
            *angle = "30 deg".into();
        }
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert!(h.app.dialog.is_none(), "Create closes the dialog: {:?}", status_error(&h.app));
        let planes = solidcraft_engine::view::construction_planes(&h.app.session);
        let (id, _, pl) = planes.last().expect("the tangent plane is created");
        // XZ faces ±Y; turned 30° about the axis (Z), on the side of the pick (+X).
        let n = Vec3::new(0.5, -(3f64.sqrt()) / 2.0, 0.0);
        assert!(pl.normal().cross(n).len() < 1e-6 && (pl.origin - n * 10.0).dot(n).abs() < 1e-6, "{pl:?}");
        let reopened = for_feature(&h.app, *id, None).expect("the plane opens for editing");
        assert!(matches!(&reopened.kind, Kind::TangentPlane { angle } if angle == "30 deg"), "{:?}", reopened.kind);
        assert_eq!(reopened.inputs[1].items, vec![Sel::Plane { name: "XZ".into(), feature: None }]);
        assert_eq!(reopened.inputs[0].items.len(), 1, "the face is picked again");
    }

    /// #26900: a construction point in At point places the tangent plane where the point is, and
    /// editing the plane brings the point back, still sent as it was saved.
    #[test]
    fn tangent_plane_touches_at_a_construction_point() {
        let mut h = Harness::new();
        cylinder(&mut h);
        // The top rim, picked away from the seam's vertex at +X.
        h.app.run("construct.point.along_path", json!({"path": {"edge": [0, 10, 20]}, "t": 0.25, "name": "P"})).unwrap();
        let points = solidcraft_engine::view::construction_points(&h.app.session);
        let (pid, p) = points.iter().find(|c| c.1 == "P").map(|c| (c.0, c.2)).expect("the point along the rim");
        h.step(&json!({"click": {"world": [10, 0, 10]}})).unwrap(); // the outer cylindrical face
        h.step(&json!({"start": "construct.plane.tangent"})).unwrap();
        h.frames(2);
        let d = h.app.dialog.as_mut().expect("the dialog opens");
        d.inputs[2].items = vec![Sel::ConstructionPoint { name: "P".into(), feature: None }];
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert!(h.app.dialog.is_none(), "Create closes the dialog: {:?}", status_error(&h.app));
        let planes = solidcraft_engine::view::construction_planes(&h.app.session);
        let (id, _, pl) = planes.last().expect("the tangent plane is created");
        // It touches the side where the point is, square to the radius there.
        let n = Vec3::new(p.x, p.y, 0.0);
        assert!(pl.normal().cross(n).len() < 1e-6 * n.len() && (p - pl.origin).dot(pl.normal()).abs() < 1e-6, "{p:?} {pl:?}");
        assert!((p.z - 20.0).abs() < 1e-6 && Vec3::new(p.x - 10.0, p.y, 0.0).len() > 1.0, "on the rim, away from the face pick: {p:?}");
        let reopened = for_feature(&h.app, *id, None).expect("the plane opens for editing");
        assert_eq!(reopened.inputs[2].items, vec![Sel::ConstructionPoint { name: "P".into(), feature: Some(pid) }]);
        assert!(reopened.extra.contains_key("point"), "the saved point is sent until another is picked");
        // Another point picked there is sent in its place.
        h.app.run("construct.point.along_path", json!({"path": {"edge": [0, 10, 20]}, "t": 0.5, "name": "Q"})).unwrap();
        let mut reopened = for_feature(&h.app, *id, None).expect("the plane opens for editing");
        reopened.active = 2;
        reopened.pick(&h.app.session, Sel::ConstructionPoint { name: "Q".into(), feature: None });
        let commands = preview_commands(&h.app, &reopened).expect("the edit forms a command");
        assert!(commands[0].1.to_string().contains("\"Q\""), "{commands:?}");
    }

    /// #36438: At point offers snap points, as Offset Plane's Through point does, and sends one as
    /// the snap it is, so the plane follows the edge it was taken from.
    #[test]
    fn tangent_plane_takes_a_snap_point_at_point() {
        use solidcraft_engine::snap::{SnapKind, SnapPoint};
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "B"})).unwrap();
        h.step(&json!({"start": "construct.plane.tangent"})).unwrap();
        h.frames(1);
        // The middle of the front bottom edge, on the front face.
        let middle = Vec3::new(20.0, 0.0, 0.0);
        let edge = Sel::Edge { body: "B".into(), index: 0, point: Vec3::new(10.0, 0.0, 0.0) };
        h.app.viewport.snapped = vec![(edge, SnapPoint { at: middle, kind: SnapKind::Middle, body: "B".into() })];
        let d = h.app.dialog.as_mut().expect("the dialog opens");
        d.inputs[0].items = vec![Sel::Face { body: "B".into(), index: 0, point: Vec3::new(20.0, 0.0, 10.0) }];
        // A snap point is on no body: the row takes it only if it accepts snap points.
        let sel = d.inputs[2].accepts(&Hit::Vertex { body: String::new(), point: middle }, None, |_, _| false).expect("At point takes a snap point");
        d.active = 2;
        d.pick(&h.app.session, sel);
        assert_eq!(d.inputs[2].items.len(), 1);
        let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert_eq!(commands[0].1["point"]["type"], "snap", "{commands:?}");
    }

    /// #26900: At point is optional, so it takes no pick by itself: a reference plane picked keeps its
    /// row active, and an edit of a plane without a point takes none from what is selected.
    #[test]
    fn tangent_plane_takes_a_point_only_when_asked() {
        let mut h = Harness::new();
        cylinder(&mut h);
        h.app.run("construct.point.along_path", json!({"path": {"edge": [0, 10, 20]}, "t": 0.25, "name": "P"})).unwrap();
        h.app.run("construct.plane.tangent", json!({"face": {"face": [10, 0, 10]}})).unwrap();
        let id = solidcraft_engine::view::construction_planes(&h.app.session).last().expect("the tangent plane is created").0;
        h.app.session.selection = vec![Sel::ConstructionPoint { name: "P".into(), feature: None }];
        let mut d = for_feature(&h.app, id, None).expect("the plane opens for editing");
        assert_eq!(d.inputs[2].items, vec![], "the plane has no point");
        d.active = 1;
        d.pick(&h.app.session, Sel::Plane { name: "XZ".into(), feature: None });
        assert_eq!((d.inputs[1].items.len(), d.active), (1, 1), "another plane can replace the reference");
    }
}

#[cfg(test)]
mod preselected_sketch_line_tests {
    //! #8927: a click on a body edge that a shown sketch's line lies on picks the sketch line;
    //! Fillet and Chamfer, which take edges and no sketch curves, take it as that edge.
    use super::*;
    use crate::scenario::Harness;

    #[test]
    fn fillet_preselection_moves_a_vertex_click_onto_the_selected_edge() {
        let mut h = Harness::new();
        assert!(h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 25, "body_name": "B"})).is_ok());
        let Ok(state) = h.app.session.world_state() else { panic!("missing state") };
        let Some(body) = state.body("B") else { panic!("missing body B") };
        let Some(edge) = body.mesh().edges.iter().position(|points| {
            points.iter().any(|p| p.dist(Vec3::new(40.0, 0.0, 25.0)) < 1e-6) && points.iter().any(|p| p.dist(Vec3::new(40.0, 30.0, 25.0)) < 1e-6)
        }) else {
            panic!("top rear edge missing");
        };
        let picked = Sel::Edge { body: "B".into(), index: edge, point: Vec3::new(40.0, 0.0, 25.0) };
        let result = fillet_edges(&h.app.session, &picked, false);
        assert!(matches!(result.as_slice(), [Sel::Edge { point, .. }] if point.dist(Vec3::new(40.0, 15.0, 25.0)) < 1e-6), "{result:?}");
    }

    /// A 40 × 30 × 10 box made from a sketch on its top face, with that sketch shown.
    fn box_under_its_sketch(h: &mut Harness) {
        for (command, params) in [
            ("sketch.create", json!({"plane": "XY", "offset": 10})),
            ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"distance": -10})),
        ] {
            h.step(&json!({"call": "engine.execute", "params": {"command": command, "params": params}})).unwrap();
        }
        h.step(&json!({"call": "ui.set", "params": {"shownSketches": [1]}})).unwrap();
        h.step(&json!({"call": "ui.view", "params": {"view": "iso"}})).unwrap();
        h.frames(2);
    }

    #[test]
    fn a_preselected_sketch_line_on_an_edge_fills_the_edges_input() {
        for (command, kind) in [("solid.fillet", "FilletFeature"), ("solid.chamfer", "ChamferFeature")] {
            let mut h = Harness::new();
            box_under_its_sketch(&mut h);
            h.step(&json!({"click": {"world": [20, 0, 10]}})).unwrap(); // the top front edge
            h.frames(2);
            assert!(
                matches!(h.app.session.selection.as_slice(), [Sel::SketchCurve { .. } | Sel::ExternalSketchCurve { .. }]),
                "the click picks the sketch line: {:?}",
                h.app.session.selection
            );
            h.step(&json!({"start": command})).unwrap();
            h.frames(2);
            let d = h.app.dialog.as_ref().expect("the dialog opens");
            assert!(
                matches!(d.inputs[0].items.first(), Some(Sel::Edge { point, .. }) if point.dist(Vec3::new(20.0, 0.0, 10.0)) < 1e-6),
                "{command}: the line under the selection is its edge: {:?}",
                d.inputs[0].items
            );
            h.step(&json!({"key": "Enter"})).unwrap();
            h.frames(2);
            let made = h.app.session.doc.features.iter().filter(|f| format!("{:?}", f.kind).starts_with(kind.trim_end_matches("Feature"))).count();
            assert_eq!(made, 1, "{command} runs on the edge");
        }
    }
}

#[cfg(test)]
mod section_plane_tests {
    //! Section Analysis keeps the construction plane it picked, by its name (#7313 review).

    use super::*;
    use crate::scenario::Harness;

    /// An older design can hold a construction plane named like a world plane (`Top`): the
    /// commands refuse the name today, so the fixture renames the feature by hand and has the
    /// model follow the rename, as the engine follows `timeline.rename` (a name labels a
    /// feature, it builds nothing). The cut stands where the feature stands, not at the world
    /// plane of the same name; a picked datum key or origin alias still reaches its plane
    /// through [`plane_by_name`].
    #[test]
    fn section_keeps_a_construction_plane_of_a_world_plane_name() {
        let mut h = Harness::new();
        h.app.run("construct.plane.offset", json!({"base":"XY","offset":"2 mm","name":"Old plane"})).unwrap();
        let id = h.app.session.doc.features.iter().find(|f| f.name == "Old plane").unwrap().id;
        h.app.session.doc_mut().feature_mut(id).unwrap().name = "Top".into();
        assert!(h.app.session.model.rename_feature(&h.app.session.doc, id), "the model follows the rename");
        h.step(&json!({"start":"inspect.section"})).unwrap();
        h.frames(2);
        h.app.dialog.as_mut().expect("the section dialog opens").inputs[0].items.push(Sel::Plane { name: "Top".into(), feature: None });
        let d = h.app.dialog.as_ref().expect("the section dialog opens");
        let commands = dialog_commands(&h.app, d).unwrap();
        let (cmd, p) = commands.first().unwrap();
        assert_eq!(cmd, "inspect.section");
        assert_eq!(p["plane"]["origin"], json!([0.0, 0.0, 2.0]), "the construction plane, not the world plane of the same name: {p}");
    }

    /// A picked component origin item key reaches its plane once its Origin folder is shown,
    /// and a picked design origin plane goes to the command by name, as before: the
    /// feature-first lookup only takes a construction plane that really carries the name.
    #[test]
    fn section_still_reaches_datums_and_origin_aliases() {
        use solidcraft_engine::origins;
        let mut h = Harness::new();
        h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap();
        let occurrence = h.app.session.doc.occurrences.iter().find(|o| o.component != 0).unwrap().id;
        h.app.run("occurrence.move", json!({"occurrence":occurrence,"translate":[0,0,5]})).unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        h.app.run("browser.visibility", json!({"tree_folders":[origins::folder(&[occurrence])],"visible":true})).unwrap();
        h.step(&json!({"start":"inspect.section"})).unwrap();
        h.frames(2);
        h.app.dialog.as_mut().expect("the section dialog opens").inputs[0]
            .items
            .push(Sel::Plane { name: origins::key(&[occurrence], "XY"), feature: None });
        let d = h.app.dialog.as_ref().expect("the section dialog opens");
        let commands = dialog_commands(&h.app, d).unwrap();
        let (_, p) = commands.first().unwrap();
        assert_eq!(p["plane"]["origin"], json!([0.0, 0.0, 5.0]), "the datum follows its placement: {p}");
        h.app.dialog.as_mut().expect("the section dialog stays open").inputs[0].items.clear();
        h.app.dialog.as_mut().expect("the section dialog stays open").inputs[0].items.push(Sel::Plane { name: "XY".into(), feature: None });
        let d = h.app.dialog.as_ref().expect("the section dialog stays open");
        let commands = dialog_commands(&h.app, d).unwrap();
        let (_, p) = commands.first().unwrap();
        assert_eq!(p["plane"], json!("XY"), "the design's own plane goes to the command by name: {p}");
    }

    /// The Browser lets a component's origin plane be picked while its Origin folder is hidden,
    /// as it is by default: the cut goes on that plane, at its placement (#30152).
    #[test]
    fn section_cuts_on_a_picked_component_origin_plane_while_its_folder_is_hidden() {
        use solidcraft_engine::origins;
        let mut h = Harness::new();
        h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap();
        let occurrence = h.app.session.doc.occurrences.iter().find(|o| o.component != 0).unwrap().id;
        h.app.run("occurrence.move", json!({"occurrence":occurrence,"translate":[0,0,5]})).unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        let key = origins::key(&[occurrence], "XY");
        assert!(!h.app.session.construction_visible(&key), "a component's origin starts hidden");
        h.step(&json!({"start":"inspect.section"})).unwrap();
        h.frames(2);
        h.app.dialog.as_mut().expect("the section dialog opens").inputs[0].items.push(Sel::Plane { name: key, feature: None });
        let d = h.app.dialog.as_ref().expect("the section dialog opens");
        let commands = dialog_commands(&h.app, d).unwrap();
        let (_, p) = commands.first().unwrap();
        assert_eq!(p["plane"]["origin"], json!([0.0, 0.0, 5.0]), "the picked plane, at its placement: {p}");
    }
}

#[cfg(test)]
mod fillet_chain_pick_tests {
    use super::*;
    use crate::scenario::Harness;
    use cad_geom::det::DetMath;

    fn plate() -> Harness {
        let mut h = Harness::new();
        h.app.run("sheet.manage_rules", json!({"name": "AL2", "thickness": "2 mm", "bend_radius": "2 mm", "active": true})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[100,60]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sheet.flange", json!({"sketch":"Base","body_name":"Plate"})).unwrap();
        h.app.session.selection.clear();
        h
    }

    fn face_at(h: &Harness, point: Vec3) -> Sel {
        let index = h.app.session.model.state().body("Plate").unwrap().body.face_at(point, 1e-6).unwrap();
        Sel::Face { body: "Plate".into(), index, point }
    }

    #[test]
    fn sheet_face_keeps_boundary_selection_until_corners_are_requested() {
        let mut h = plate();
        let face = face_at(&h, Vec3::new(50., 30., 2.));
        h.app.session.selection = vec![face.clone()];
        for command in ["solid.fillet", "solid.chamfer"] {
            let mut d = Dialog::for_command(&h.app, command).unwrap();
            assert!(!d.sheet_corners);
            assert_eq!(d.inputs[0].items.as_slice(), std::slice::from_ref(&face), "preselection");
            d.pick(&h.app.session, face.clone());
            assert!(d.inputs[0].items.is_empty());
            d.pick(&h.app.session, face.clone());
            assert_eq!(d.inputs[0].items.as_slice(), std::slice::from_ref(&face), "click");
            d.take_box(&h.app.session, vec![face.clone()], false);
            assert_eq!(d.inputs[0].items.as_slice(), std::slice::from_ref(&face), "marquee");
            d.set_sheet_corners(&h.app.session, true);
            assert_eq!(d.inputs[0].items.len(), 4);
            d.set_sheet_corners(&h.app.session, false);
            assert_eq!(d.inputs[0].items.as_slice(), std::slice::from_ref(&face));
            d.set_sheet_corners(&h.app.session, true);
            let first = d.inputs[0].items[0].clone();
            d.remove_listed(&h.app.session, 0, 0, &first);
            d.set_sheet_corners(&h.app.session, false);
            assert_eq!(d.inputs[0].items.len(), 3);
            assert!(d.inputs[0].items.iter().all(|x| matches!(x, Sel::Edge { .. }) && !selection::same_item(x, &first)));
        }
    }

    #[test]
    fn sheet_face_excludes_the_convex_corner_inside_a_converted_l_shaped_hole() {
        let mut h = Harness::new();
        h.app.run("sheet.manage_rules", json!({"name": "AL2", "thickness": "2 mm", "bend_radius": "2 mm", "active": true})).unwrap();
        h.app.run("solid.box", json!({"length":100,"width":60,"height":2,"body_name":"Plate"})).unwrap();
        // The hole turns inward at (30,20), making the material there convex.
        for (length, width) in [(20, 10), (10, 20)] {
            h.app
                .run("solid.box", json!({"corner":[20,10,-1],"length":length,"width":width,"height":4,"operation":"cut","targets":["Plate"]}))
                .unwrap();
        }
        h.app.run("sheet.convert", json!({"body":"Plate","face":[50,30,2]})).unwrap();
        h.app.session.selection.clear();
        let state = h.app.session.model.state();
        let plate = &state.body("Plate").unwrap().body;
        assert!(plate.face_at(Vec3::new(30., 25., 1.), 1e-6).is_some(), "the converted plate still has the inner wall");
        for z in [0., 2.] {
            let face = face_at(&h, Vec3::new(50., 30., z));
            let mut d = Dialog::for_command(&h.app, "solid.chamfer").unwrap();
            d.set_sheet_corners(&h.app.session, true);
            d.pick(&h.app.session, face);
            assert_eq!(d.inputs[0].items.len(), 4);
            for (x, y) in [(0., 0.), (100., 0.), (100., 60.), (0., 60.)] {
                assert!(d.inputs[0].items.iter().any(|item| matches!(item, Sel::Edge { point, .. } if point.dist(Vec3::new(x,y,1.)) < 1e-6)));
            }
        }
    }

    #[test]
    fn sheet_face_picks_the_four_base_corners() {
        for command in ["solid.fillet", "solid.chamfer"] {
            let mut h = plate();
            let top = face_at(&h, Vec3::new(50., 30., 2.));
            let bottom = face_at(&h, Vec3::new(50., 30., 0.));
            h.app.session.selection = vec![top.clone(), bottom.clone()];
            let mut d = Dialog::for_command(&h.app, command).unwrap();
            d.set_sheet_corners(&h.app.session, true);
            assert_eq!(d.inputs[0].items.len(), 4, "both caps give the same corners");
            for (x, y) in [(0., 0.), (100., 0.), (100., 60.), (0., 60.)] {
                assert!(d.inputs[0].items.iter().any(|item| matches!(item, Sel::Edge { point, .. } if point.dist(Vec3::new(x,y,1.)) < 1e-6)));
            }
            d.pick(&h.app.session, bottom);
            assert!(d.inputs[0].items.is_empty());
            d.pick(&h.app.session, top.clone());
            let first = d.inputs[0].items[0].clone();
            d.pick(&h.app.session, first);
            assert_eq!(d.inputs[0].items.len(), 3);
            d.pick(&h.app.session, top);
            if let Kind::Fillet { chain, .. } = &mut d.kind {
                *chain = false;
            }
            d.sync_fillet_chain(&h.app.session);
            let cmds = preview_commands(&h.app, &d).unwrap();
            let (id, params) = &cmds[0];
            assert_eq!(id, command);
            assert_eq!(params["edges"].as_array().unwrap().len(), 4);
            assert!(params.get("faces").is_none());
            h.app.session.execute(id, params).unwrap();
            h.app.session.execute("sheet.flat_pattern", &json!({})).unwrap();
        }
    }

    #[test]
    fn sheet_face_picks_the_two_free_flange_corners() {
        let mut h = plate();
        h.app.run("sheet.flange", json!({"edges":[[50,0,2]],"height":20})).unwrap();
        h.app.session.selection.clear();
        let front = face_at(&h, Vec3::new(50., 0., 12.));
        for command in ["solid.fillet", "solid.chamfer"] {
            let mut d = Dialog::for_command(&h.app, command).unwrap();
            d.set_sheet_corners(&h.app.session, true);
            d.pick(&h.app.session, front.clone());
            assert_eq!(d.inputs[0].items.len(), 2);
            d.take_box(&h.app.session, vec![front.clone()], false);
            d.take_box(&h.app.session, vec![front.clone()], true);
            assert_eq!(d.inputs[0].items.len(), 2);
            for x in [0., 100.] {
                assert!(d.inputs[0].items.iter().any(|item| matches!(item, Sel::Edge { point, .. } if point.dist(Vec3::new(x,1.,20.)) < 1e-6)));
            }
            d.pick(&h.app.session, front.clone());
            assert!(d.inputs[0].items.is_empty());
        }
    }

    #[test]
    fn sheet_face_keeps_plain_body_face_intent() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":100,"width":60,"height":2,"body_name":"Plate"})).unwrap();
        let face = face_at(&h, Vec3::new(50., 30., 2.));
        h.app.session.selection = vec![face.clone()];
        for command in ["solid.fillet", "solid.chamfer"] {
            let mut d = Dialog::for_command(&h.app, command).unwrap();
            d.set_sheet_corners(&h.app.session, true);
            assert_eq!(d.inputs[0].items.as_slice(), std::slice::from_ref(&face));
        }
    }

    #[test]
    fn fillet_and_chamfer_dialogs_accept_tangent_chain_through_a_small_chamfer_fillet_arc() {
        let y_mid = 25.0 + 2.0 * (std::f64::consts::FRAC_PI_8.det_tan() - std::f64::consts::FRAC_PI_8.det_sin());
        let z_mid = 2.0 * (std::f64::consts::FRAC_PI_8.det_cos() - 1.0);
        let want_arc_mid = Vec3::new(15.0, y_mid, z_mid);

        for (command, expect_chamfer) in [("solid.fillet", false), ("solid.chamfer", true)] {
            let mut h = Harness::new();
            h.app.run("solid.box", json!({"corner": [15, 0, -40], "length": 400, "width": 60, "height": 40, "body_name": "B"})).unwrap();
            h.app.run("solid.box", json!({"corner": [0, 20, -20], "length": 30, "width": 40, "height": 20, "operation": "join"})).unwrap();
            h.app.run("solid.chamfer", json!({"body": "B", "edges": [[7.5, 20, 0]], "distance": 5, "tangent_chain": false})).unwrap();
            h.app.run("solid.fillet", json!({"body": "B", "edges": [[7.5, 25, 0]], "radius": 2, "tangent_chain": false})).unwrap();

            let slope_guess = Vec3::new(15.0, 22.0, -2.5);
            let slope_edge = {
                let st = h.app.session.world_state().unwrap();
                let mesh = st.body("B").unwrap().mesh();
                mesh.edges
                    .iter()
                    .enumerate()
                    .min_by(|(_, a), (_, b)| polyline_mid(a).dist(slope_guess).total_cmp(&polyline_mid(b).dist(slope_guess)))
                    .map(|(i, _)| i)
                    .unwrap()
            };

            h.app.session.selection = vec![Sel::Edge { body: "B".into(), index: slope_edge, point: slope_guess }];
            h.step(&json!({"start": command})).unwrap();
            h.frames(2);

            let d = h.app.dialog.as_mut().expect("the dialog opens");
            assert!(d.inputs[0].items.len() >= 2, "{command}: expected chained edges, got {:?}", d.inputs[0].items);
            assert!(
                d.inputs[0].items.iter().any(|item| matches!(item, Sel::Edge { point, .. } if point.dist(want_arc_mid) < 1e-4)),
                "{command}: expected arc midpoint near {want_arc_mid:?} in {:?}",
                d.inputs[0].items
            );
            if let Kind::Fillet { radius, .. } = &mut d.kind {
                *radius = "0.3 mm".into();
            }
            let before_features = h.app.session.doc.features.len();
            h.step(&json!({"key": "Enter"})).unwrap();
            h.frames(2);

            assert!(h.app.dialog.is_none(), "{command}: dialog stayed open with error {:?}", h.app.dialog.as_ref().and_then(|d| d.error.as_ref()));
            assert_eq!(h.app.session.doc.features.len(), before_features + 1, "{command}: feature created");
            let created = &h.app.session.doc.features.last().unwrap().kind;
            assert_eq!(matches!(created, FeatureKind::Chamfer { .. }), expect_chamfer, "{command}: {created:?}");
        }
    }
}

#[cfg(test)]
mod saved_radii_window_tests {
    use super::*;
    use crate::scenario::Harness;

    /// A pentagonal prism saved by SolidCraft 0.69.0, its uprights asked for 6.3 and reduced to
    /// 6.229: OK in the Fillet window with nothing changed changes nothing, also after the prism
    /// got lower, when the window sends other points of the same edges. Another radius drops the
    /// saved size, and the window says so.
    #[test]
    fn ok_in_the_fillet_window_keeps_a_saved_reduced_round() {
        for height in [None, Some(12), Some(40)] {
            let mut h = Harness::new();
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../engine/src/tests/fixtures/reduced-prism-5-sides-asked-6.3-offset-top-0.69.0.sc");
            h.app.run("doc.open", json!({"path": path})).unwrap();
            if let Some(z) = height {
                h.app.run("timeline.edit", json!({"feature": "Extrude1", "set": {"extent.distance": z}})).unwrap();
            }
            h.frames(3);
            let volume = |h: &mut Harness| h.app.session.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
            let kept = |h: &Harness| match &h.app.session.doc.find_feature("R").unwrap().kind {
                FeatureKind::Fillet { saved_radii, .. } => saved_radii.len(),
                other => panic!("{other:?}"),
            };
            let before = volume(&mut h);
            if height.is_none() {
                assert!((before - 3901.2698).abs() < 1e-3, "{before}");
            }
            assert_eq!(kept(&h), 1);
            let feature = h.app.session.doc.find_feature("R").unwrap().id;
            h.app.edit_feature(feature);
            h.frames(2);
            h.step(&json!({"key": "Enter"})).unwrap();
            h.frames(3);
            assert!(h.app.dialog.is_none(), "{height:?}: closed");
            assert!((volume(&mut h) - before).abs() < 1e-6, "{height:?}: {} vs {before}", volume(&mut h));
            assert_eq!(kept(&h), 1, "{height:?}");
        }
    }

    /// The note of an edit that drops the saved size is shown as the window's status.
    #[test]
    fn a_radius_changed_in_the_app_says_the_saved_size_is_gone() {
        let mut h = Harness::new();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/src/tests/fixtures/strip-round-reduce-0.69.0.sc");
        h.app.run("doc.open", json!({"path": path})).unwrap();
        let f = serde_json::to_value(h.app.session.doc.find_feature("Strip round").unwrap()).unwrap();
        let params = json!({"edges": f["edges"], "radius": "0.2", "fit": "reduce", "turn": f["turn"]});
        h.app.run("timeline.redefine", json!({"feature": "Strip round", "command": "solid.fillet", "params": params})).unwrap();
        let status = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert!(status.contains("the smaller radius it was saved with"), "{status}");
    }
}
