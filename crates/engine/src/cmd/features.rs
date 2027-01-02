//! Solid feature commands: extrude, revolve, fillet, chamfer, primitives, combine, move.

use cad_values::{Vec2, Vec3};
use serde_json::{Value, json};
use solidcraft_doc::construct::{DatumItem, GeoRef, ObjectAt};
use solidcraft_doc::hole_clearance::clearance_size_name;
pub use solidcraft_doc::hole_clearance::{clearance_diameter, clearance_sizes};
use solidcraft_doc::{
    AxisRef, Direction, Expr, Extent, FeatureKind, LoftConnector, LoftConnectorPoint, LoftEndLeave, LoftTip, OffsetEdges, Operation, PlaneRef,
    PointExpr, ProfileSel, RailFit, SweepOrientation, SweepRail, ThinEnds, ThinSide, ThinWall, Touching, expr::Kind, point_expr,
};
use solidcraft_doc::{BodyName, ObjectRef, SketchId, SplitSheet};
use solidcraft_doc::{Dir, FacePick, Position};
use solidcraft_geom::prelude::*;

use super::CommandSpec;
use super::optional_flag;
use crate::params::{
    UNKNOWN_COMMAND, bad, bool_, direction3, expr, expr_problem, name_or_id_values, opt_vec3, pattern_skip, req_expr, str_, string_list,
    string_list_or_default, vec2, vec3,
};
use crate::schema::component::IndependentPlacement;
use crate::schema::face_edits::{DeleteFaceParams, OffsetFaceParams, TransformFaceParams};
use crate::schema::features::SweepParams;
use crate::schema::features::{
    AppliedRadius, BoundingSolidParams, BoxParams, ChamferParams, CombineParams, CombineResult, ConeParams, CylinderParams, DraftParams,
    ExtrudeParams, FeatureNotice, FeatureResult, FilletParams, FilletResult, FingerJointParams, MirrorParams, MirrorResult, MoveParams, MoveResult,
    NoticeAction, OffsetPlaneParams, PipeParams, PlaneAtAngleParams, PressPullParams, PressPullResult, RevolveParams, ScaleParams, ShellParams,
    SphereParams, TorusParams, WedgeParams,
};
use crate::schema::features::{PatternCircularParams, PatternPathParams, PatternRectangularParams, PatternResult};
use crate::schema::features::{ThreadFeatureResult, ThreadParams};
use crate::schema::hole::HoleParams;
use crate::schema::inspect::ModelThread;
use crate::schema::split::{SplitBodyParams, SplitFaceParams, TrimPieceParams};
use crate::schema::surface::SolidLoftParams;
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const BOX_CONTRACT: TypedContract<BoxParams> = TypedContract::new();
const EXTRUDE_CONTRACT: TypedContract<ExtrudeParams> = TypedContract::new();
const HOLE_CONTRACT: TypedContract<HoleParams> = TypedContract::new();
const REVOLVE_CONTRACT: TypedContract<RevolveParams> = TypedContract::new();
const CYLINDER_CONTRACT: TypedContract<CylinderParams> = TypedContract::new();
const SPHERE_CONTRACT: TypedContract<SphereParams> = TypedContract::new();
const TORUS_CONTRACT: TypedContract<TorusParams> = TypedContract::new();
const CONE_CONTRACT: TypedContract<ConeParams> = TypedContract::new();
const WEDGE_CONTRACT: TypedContract<WedgeParams> = TypedContract::new();
const PIPE_CONTRACT: TypedContract<PipeParams> = TypedContract::new();
const SWEEP_CONTRACT: TypedContract<SweepParams> = TypedContract::new();
const LOFT_CONTRACT: TypedContract<SolidLoftParams> = TypedContract::new();
const BOUNDING_SOLID_CONTRACT: TypedContract<BoundingSolidParams> = TypedContract::new();
const SCALE_CONTRACT: TypedContract<ScaleParams> = TypedContract::new();
const COMBINE_CONTRACT: TypedContract<CombineParams> = TypedContract::new();
const OFFSET_PLANE_CONTRACT: TypedContract<OffsetPlaneParams> = TypedContract::new();
const PLANE_AT_ANGLE_CONTRACT: TypedContract<PlaneAtAngleParams> = TypedContract::new();
/// `solid.fillet`'s and `solid.chamfer`'s `after` ([`after_feature`]), for their params doc.
macro_rules! after_doc {
    () => {
        "after?: feature id|name (the feature goes right after that one in the timeline: its edges are picked on the bodies as they were there, \
         the later features are built again, and the history marker stays after the same features; one undo step; not past the marker; \
         refused when a later feature that worked would fail, unless allow_errors?: bool (default false): then made, and broken: [{feature, error}] lists the features it broke)"
    };
}

const FILLET_CONTRACT: TypedContract<FilletParams> = TypedContract::new();
const CHAMFER_CONTRACT: TypedContract<ChamferParams> = TypedContract::new();
const SPLIT_FACE_CONTRACT: TypedContract<SplitFaceParams> = TypedContract::new();
const SPLIT_BODY_CONTRACT: TypedContract<SplitBodyParams> = TypedContract::new();
const PATTERN_CIRCULAR_CONTRACT: TypedContract<PatternCircularParams> = TypedContract::new();
const PATTERN_RECTANGULAR_CONTRACT: TypedContract<PatternRectangularParams> = TypedContract::new();
const PATTERN_PATH_CONTRACT: TypedContract<PatternPathParams> = TypedContract::new();
const PRESS_PULL_CONTRACT: TypedContract<PressPullParams> = TypedContract::new();
const MOVE_CONTRACT: TypedContract<MoveParams> = TypedContract::new();
const DELETE_FACE_CONTRACT: TypedContract<DeleteFaceParams> = TypedContract::new();
const OFFSET_FACE_CONTRACT: TypedContract<OffsetFaceParams> = TypedContract::new();
const TRANSFORM_FACE_CONTRACT: TypedContract<TransformFaceParams> = TypedContract::new();
const SHELL_CONTRACT: TypedContract<ShellParams> = TypedContract::new();
const DRAFT_CONTRACT: TypedContract<DraftParams> = TypedContract::new();
const MIRROR_CONTRACT: TypedContract<MirrorParams> = TypedContract::new();
const FINGER_JOINT_CONTRACT: TypedContract<FingerJointParams> = TypedContract::new();
const THREAD_CONTRACT: TypedContract<ThreadParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("solid.extrude", "Extrude", crate::checked!("solid.extrude", extrude)).begins_edit()
        .at("SOLID", "CREATE")
        .icon("extrude")
        .key("E")
        .contract(&EXTRUDE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .from_selection(super::model_selection::profiles)
        .params(concat!(
            "distance: expr (or through_all: true, or to_next: true); ",
            "to_next?: bool (To Next, or extent: to_next: each part of the profile runs on, one way as `direction` says, until it first meets a solid body's material, or, where it starts inside it, until it leaves it; a part that meets no body, or runs on past the side of a body covering only part of it, is refused; a profile partly inside a body and partly outside is refused too, except for a Cut, which cuts from the part that starts inside; a Cut that starts wholly outside every body is refused; not with to, through_all, a second side, symmetric, a taper or a thin wall); ",
            "profile_offset?: expr (default 0: every side of the profile moved by this in the sketch plane before it is extruded, per side: positive outward, so a cut of a 10 mm circle with 0.2 mm makes a 10.4 mm hole, negative into the material; the sketch stays as drawn, holes of the profile move the other way, and corners stay sharp; refused where nothing of the profile is left; not with thin); ",
            "taper?: angle expr (positive: outward, so the far end is larger along the extrusion direction; negative: inward, so the far end is smaller; with direction: symmetric it drafts both halves from the start plane, with distance2 the first side); ",
            "taper2?: angle expr (with distance2: the second side's taper, drafted from the start plane the same way; default: taper; a second side through_all2 or to2 takes no taper yet, refused); ",
            "corner?: preserve_curvature|tangent|round (how a taper closes a sharp corner its offset opens: each wall continues as itself, a line's plane or an arc's cone, until it meets its neighbour; each continues straight along its end tangent; or an arc about the corner. Without it, each profile preserves curvature where every curve is a line or an arc and takes tangent where another curve has a corner, and the feature's warning says so; a corner rule given is kept, and refused where the kernel cannot build it); ",
            "sketch?: id|name (default: active or last sketch); ",
            "profiles?: all | [index] | [{curves: [ids]}] (the profile whose outer loop is made of exactly these curves, or pieces of them; found again on every recompute, so it follows parameter changes; islands inside are its holes; an error when no profile or several match) | [{point:[x,y]}] (index and point picks are stored by their curves when that finds the same profile; a pick on a drawn profile that reference geometry, such as the projected outline of the face the sketch is on, cuts into regions takes the whole drawn profile); ",
            "exact_regions?: bool (each index or point pick is exactly the region it names, as the dialogs send); ",
            "default: every drawn profile, except that a loop inside another is its hole and a loop inside that hole is material again, and a region that closed loops crossing each other shut off but none of them holds is left out; ",
            "face?: [x,y,z] (extrude a planar body face instead of a sketch profile; refused with sketch or profiles); ",
            "faces?: [[x,y,z],…] (coplanar faces of one body); ",
            "face_body?: name (whose face, where faces of several bodies meet at the point); ",
            "fixed?: true (with face or faces: start on the face's plane as a fixed plane, which won't follow later changes to the face; for a face whose history can't keep an attachment, such as a converted mesh's); ",
            "direction?: positive|negative|symmetric (distance is total thickness, split evenly around the start plane); ",
            "convention?: total_distance|legacy_per_side (how a symmetric distance is read; default total_distance, split evenly around the start plane; legacy_per_side: the distance on each side, as older symmetric extrudes keep); ",
            "distance2?: expr (Two Sides: a second distance on the side direction leaves free, the first side may be through_all or to; with direction: negative the first side goes against the normal and distance2 along it; a negative distance only turns its own side over); ",
            "through_all2?: bool (Two Sides: the second side runs through all, instead of distance2); ",
            "to2?: [x,y,z] (Two Sides: the second side ends at that vertex, point or face parallel to the sketch, instead of distance2; a curved or slanted face is not supported yet and is refused), or a plane parallel to the sketch or a construction point the second side follows when it moves, as for `to` (a plane at a slant is refused), with to_offset2?: expr (past it); ",
            "start_offset?: expr (along the sketch normal, also with direction: negative); ",
            "symmetric_offset?: bool (with direction: symmetric and start_offset: offset both sides symmetrically away from the sketch plane, leaving a clearance gap); ",
            "to?: [x,y,z] (To Object: a face, vertex or point; to_offset?: expr past it; extend_to_face?: bool, default false: carry the To face's surface on past its edges (a plane without end; a cylinder, cone, sphere or torus along its surface) so a profile wider than the face, or over a bore in it, ends on it instead of being refused; refused where that surface never crosses the extrusion's path over part of the profile, and not with a taper), or a plane or point the extrude follows when it moves: {plane: XY|name} or a plane's name (parallel to the sketch: ends on it; at a slant: the end is cut along it; along the extrusion: refused), {construct_point: name} or a point of another sketch {sketch, point} (ends on the plane through it, parallel to the sketch); ",
            "to_body_apart?: bool (kept for older designs: a Join To Object joins the bodies `to` and the second side's `to2` lie on only when they are among the targets; false, which designs saved before that keep, joins them whatever the targets say; an edit that leaves it out keeps the extrude's own); ",
            "from?: [x,y,z] (From Object: start at that face or point; on a flat face at a slant the start follows the face, and a distance moves it along the extrusion), or a plane or point it follows, as for `to`; ",
            "operation?: new|join|cut|intersect|auto|new_component (auto: cut into a body, otherwise join existing solids; new in an empty component. new_component: new bodies in a new component under the active one, which stays active; the feature belongs to that component); ",
            "component_name?: string (with new_component: the component's name; default Component1, Component2…); ",
            "new_component?: bool (true: as operation new_component; false, in timeline.redefine: take the feature out of the component it started); ",
            "touching?: separate|one_body (for new extrude, revolve, or sweep bodies, one_body unites all profiles under body_name; separate keeps one body per profile. For joins: separate, the default, makes each piece that touches another only along an edge or at a point a body of its own and keeps pieces that touch nothing in one body; one_body keeps every piece in one body); keep_removed?: bool (a cut only: each body the cut takes material from also gives a new body of that material, the first named body_name; default false); ",
            "targets?: [body] (Join from a face, or from a sketch on a body's face, defaults to that face's body and, To Object, the body `to` lies on; explicit targets or participants override)",
            feature_common_doc!(all_bodies_touched),
            "; with all_bodies_touched, a Cut or Intersect from a profile on the face of a body in a component inside the active one still changes only the bodies of that component",
            "; thin?: true (Thin: a wall along sketch curves instead of the profiles) with curves?: [curve ids] (open chains and closed loops, joined where they meet end to end; default: every drawn curve of the sketch) or profiles (the wall follows their outline, outer and holes, only the pieces of the curves that bound them; not with curves), thickness: expr, side?: center|inside|outside|two_sides (a closed loop's inside is the area it encloses, an open chain's the side it bends toward, a straight line's the left of its first curve as drawn; default center), thickness2?: expr (two_sides: the thickness outside), whole_curves?: bool (default true: the wall's offsets of one spline or ellipse on one side are one face; false: a face per fitted piece, as thin extrudes saved before it keep), close_ends?: none|start|end|both (default none: the space inside a closed wall is open at both ends; start, end or both close it there with a plate as thick as the wall: start is the end at the sketch, with two sides the second side's end, with symmetric the low end, and end is the other one; not with a taper, To Next, symmetric_offset or an end on a slanted or curved face); ",
            "corners are mitred, crossing walls are one",
        )),
    CommandSpec::new("solid.revolve", "Revolve", crate::checked!("solid.revolve", revolve)).begins_edit()
        .at("SOLID", "CREATE")
        .icon("revolve")
        .contract(&REVOLVE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .from_selection(super::model_selection::profiles)
        .params(concat!(
            "axis: sketch line id | x | y (sketch axes) | X|Y|Z (world) | {type: world, axis: X|Y|Z} (as returned by timeline.inspect) | {sketch, curve} (a line of another sketch, followed in that sketch) | construction axis name (followed when edited) | {origin, dir} (origin: numbers or length expressions, followed when parameters change) | {edge|face: [x,y,z]} (a straight or circular edge, or a cylinder, cone or torus face: about its axis, followed as the model changes); ",
            "angle?: expr (default 360 deg; positive turns the profile towards the sketch normal's side, whichever way the axis points); ",
            "angle2?: expr (Two Sides: the other side's angle); ",
            "direction?: symmetric (angle split either side, independent of axis direction); ",
            "convention?: sketch_normal|legacy_axis_start (default sketch_normal; legacy retains older angular starts); ",
            "to?: [x,y,z] (To Object: turn until that face, vertex or point), or a plane or construction point the revolve follows when it moves: {plane: XY|name} or a plane's name (a plane through the axis: turns to the first half of it met; a plane that does not hold the axis: the solid ends in it, each point of the profile turning until it meets it), {construct_point: name}, or {face:[x,y,z]} (a planar face, whose plane the solid ends in, as a plane that does not hold the axis); ",
            "sketch?, profiles? | face: [x,y,z] (a planar body face as the profile) and face_body?: name (whose face, where faces of several bodies meet) and fixed?: true (the face's plane as a fixed plane, as solid.extrude's), operation?: new|join|cut|intersect|new_component (new_component: the new body in a new component under the active one, which stays active; the feature belongs to that component), component_name?: string (with new_component: the component's name; default Component1, Component2…), new_component?: bool (true: as operation new_component; false, in timeline.redefine: take the feature out of the component it started), touching?, keep_removed?: bool (as solid.extrude's), targets?",
            feature_common_doc!(all_bodies_touched),
            "; with all_bodies_touched, a Cut or Intersect from a profile on the face of a body in a component inside the active one still changes only the bodies of that component",
        )),
    CommandSpec::new("solid.sweep", "Sweep", crate::checked!("solid.sweep", sweep)).begins_edit()
        .at("SOLID", "CREATE")
        .icon("sweep")
        .contract(&SWEEP_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "sketch: profile sketch; ",
            "profiles?; ",
            "face?: [x,y,z] (a planar body face as the profile, its edges projected into a sketch on it) and face_body?: name (whose face, where faces of several bodies meet) and fixed?: true (the face's plane as a fixed plane, as solid.extrude's); ",
            "path_sketch: sketch; ",
            "path: [curve ids in order; an entry {sketch, curve} is a curve of that sketch, so the path may join curves of several sketches (#16168)]; ",
            "path_body?: body name; ",
            "path_edges?: [points on its edges] (the path is a chain of that body's edges, instead of a sketch's curves); ",
            "orientation?: perpendicular (default: square to the path, turning with it) | parallel (as drawn: the profile moves without turning; the path must keep crossing its plane) | [x,y,z] (square to the path, its turn about the path fixed by this direction) | {faces: [points on faces], body: name, angle?: angle expr} (square to the path, its turn about the path fixed by the faces of that body the path lies on: the profile keeps the angle to their normal it has at the start, turned by `angle` there (default 0, right hand about the path); refused where the path is more than 0.01 mm off the faces, runs along the edge between two of them, or crosses a sharp one at a slant); ",
            "twist?: angle expr (the profile turns this much about the path over its length; within 50 turns); ",
            "scale?: expr (the profile's scale at the end, linear along the path; 0.01…100); ",
            "rails?: [{sketch?: sketch (default path_sketch), curves: [curve ids in order; a piece {edge: [x,y,z], body?} is an edge of a body, included in a new 3D sketch as a linked curve]}] (guide rails, one or two, each meeting every plane square to the path once along it, from the end nearest the path's start: one rail turns the profile so its point where the rail starts stays on the rail and scales it with the rail's distance from the path; two rails carry it between them, its points where they start staying on both; rails take the default orientation, no twist and no scale, and a path without sharp corners); ",
            "rail_fit?: scale (default: the profile grows and shrinks evenly) | stretch (only across to the rail, between the rails); ",
            "whole_curves?: bool (default true: each run of spans of one spline or ellipse, and of lines in one straight line, is one wall, as solid.extrude's walls are; false: a wall per segment, as sweeps saved before it keep; a twist, scale, rails, a direction or faces sweep as before either way); ",
            "operation?: new|join|cut|intersect|new_component (new_component: the new body in a new component under the active one, which stays active; the feature belongs to that component), component_name?: string (with new_component: the component's name; default Component1, Component2…), new_component?: bool (true: as operation new_component; false, in timeline.redefine: take the feature out of the component it started), touching?, keep_removed?: bool (as solid.extrude's), targets?",
            feature_common_doc!(all_bodies_touched),
        )),
    CommandSpec::new("solid.loft", "Loft", crate::checked!("solid.loft", loft)).begins_edit()
        .at("SOLID", "CREATE")
        .icon("loft")
        .contract(&LOFT_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "sections: [{sketch, profiles?} | {sketch, profiles_3d: [index]} (one flat loop of a 3D sketch, as sketch.inspect lists them: the loop's own curves in its own plane, with the loops inside it as holes; a section on a sketch with no profile in its plane and one flat 3D loop takes that loop; not with connectors, end angles or an apex) | {sketch, point: id, tip?: pointed|tangent} (the loft closes at the sketch point: pointed, the default, in an apex; tangent in a dome that reaches the point tangent to the plane through it parallel to the profile's sketch plane, not with rails) | {face: [x,y,z], body?} (a planar face of a body: its outline, which follows the face)] (2…50, in order; matching hole counts, no holes at an apex); ",
            "rails?: [{sketch, curves: [ids in order; a piece {edge: [x,y,z], body?} is an edge of a body, included in a new 3D sketch as a linked curve]}] (1…16 guide rails from the first section to the last, through every section's outline: the loft follows them between the sections, passing through every rail; not with sections that have holes; to an apex too); ",
            "rail_fit?: scale|stretch (one or two rails; with three or more it has no effect: each section is warped between them to pass through them all; default scale: with one rail the sections grow evenly with the rail's distance from their middle, with two with the distance between the rails; stretch: only that way. A side whose edge lies in one plane in every section (within 1e-9 of the loft's size; a half body's face on its symmetry plane, a flat bottom) stays in that plane when one of one or two rails lies in it (planes in at most two directions): the sections are sized along and across the plane instead of turned: with one rail as rail_fit says (scale: the rail's size both ways; stretch: each way its share of the stretch toward the rail), with two rails each way by their distance that way, and rail_fit only decides a way the two rails do not set; where that sizing cannot keep every such plane and follow the rails the sections turn as described: a rail crossing a kept plane, two rails almost level (under 1/1000 of their distance) along a way they move apart, two kept planes almost parallel (within 1e-6 rad) or crossing at under about 1e-3 rad (for a section the rails grow k times, under about 1e-3 times the square root of k) that the rails size differently across and along them, or a section whose sizing would round past 1e-9 of the loft's size (the loft within about 1e-6 rad of square to a kept plane; one rail running ahead of the other, along the line the kept planes run along, by more than about a million times the distance between the section's two guided points across that line; rails that grow the section about a million times or more)); ",
            "centerline?: {sketch, curves: [ids in order]} or {curves: [{edge: [x,y,z], body?}]} (one chain of lines, arcs and splines meeting tangent, crossing or ending on the plane of every section, in the sections' order; it need not pass through the profiles: the loft follows it like a sweep along its path, the sections between staying square to it while they blend from one profile to the next; not with rails, an apex or sections that have holes); ",
            "connectors?: [[{curve: id, at: 0…1}, …]] (at most 64, each one point on every section in order, on a curve of that section's sketch at the fraction of the curve's own parameter: the walls join these points; the vertices between pair as without them; not on sections with holes, an apex or a centerline); ",
            "leave?: [null | {angle?: degrees within 85 either way (default 0, positive turns outwards), strength?: above 0 and below 3 (default 1)}, same for the last section] (how the loft leaves its first section and arrives at its last against the loft without it; an end whose continuity is above g0 takes a strength and no angle: 1 is the loft without it, less turns towards the next section sooner, more runs on along the end's direction for longer; not with rails, an apex or a centerline); ",
            "keep_circle_starts?: bool (default false: a section that is one full circle, after a full circle on a parallel section, starts at the angle the circle before starts at, so where a circle was drawn from does not twist the walls; true keeps each circle's start where it was drawn from, so a ruled loft between circles drawn a quarter turn apart is a hyperboloid); ",
            "continuity?: [g0|g1|g2|g3, g0|g1|g2|g3] (each end, default g0: how smoothly the loft meets the straight extrusion of its first and last section, square to the section's plane, such as the walls of a body extruded from it — g0 only passes through the section, g1 tangent, g2 curvature, g3 the change of curvature; with rails the end leaves square and the loft follows the rails from there; not with an apex, a centerline, connectors, an end angle, or a strength at the other end while that is at g0); ",
            "operation?: new|join|cut|intersect|new_component (new_component: the new body in a new component under the active one, which stays active; the feature belongs to that component), component_name?: string (with new_component: the component's name; default Component1, Component2…), new_component?: bool (true: as operation new_component; false, in timeline.redefine: take the feature out of the component it started), touching?, keep_removed?: bool (as solid.extrude's), targets? (Join excludes hidden bodies from automatic targets; explicit targets or participants may include them)",
            feature_common_doc!(all_bodies_touched),
        )),
    CommandSpec::new("solid.box", "Box", crate::checked!("solid.box", prim_box)).begins_edit()
        .at("SOLID", "CREATE")
        .icon("box")
        .contract(&BOX_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "length, width, height: expr; ",
            "corner?: [x,y,z] | center?: [x,y,z] (numbers in mm or length expressions, a world point also with a moved component active; default: the component's origin; a box placed by its center stays centred there when its size changes; in a component turned other than by quarter turns length, width and height run along its own axes, and the reply warns); ",
            "operation?: new|join|cut|intersect|new_component (new_component: the new body in a new component under the active one, which stays active; the feature belongs to that component), component_name?: string (with new_component: the component's name; default Component1, Component2…), new_component?: bool (true: as operation new_component; false, in timeline.redefine: take the feature out of the component it started), touching?, keep_removed?: bool (as solid.extrude's), targets?: [body]",
            feature_common_doc!(all_bodies_touched),
        )),
    CommandSpec::new("solid.cylinder", "Cylinder", crate::checked!("solid.cylinder", prim_cylinder)).begins_edit()
        .at("SOLID", "CREATE")
        .icon("cylinder")
        .contract(&CYLINDER_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "radius | diameter, height: expr; ",
            "base?: [x,y,z] (centre of the bottom: numbers in mm or length expressions, a world point also with a moved component active; default: the component's origin); ",
            "axis?: X|Y|Z|[x,y,z] (a world direction; default: the component's own Z, and in a turned component the reply warns); ",
            "references?: [{edge: [x,y,z] on a straight edge of the face it stands on, distance: expr}] (at most two, as solid.hole's: the base centre goes that far from each edge's line, in the face's plane, and follows the edges; with a numeric base only), or [{circle: [x,y,z], offset?: [x,y]}] (as solid.hole's: on the centre of a circle or arc edge square to the axis); ",
            "operation?: new|join|cut|intersect|new_component (new_component: the new body in a new component under the active one, which stays active; the feature belongs to that component), component_name?: string (with new_component: the component's name; default Component1, Component2…), new_component?: bool (true: as operation new_component; false, in timeline.redefine: take the feature out of the component it started), touching?, keep_removed?: bool (as solid.extrude's), targets?: [body]",
            feature_common_doc!(all_bodies_touched),
        )),
    CommandSpec::new("solid.sphere", "Sphere", crate::checked!("solid.sphere", prim_sphere)).begins_edit()
        .at("SOLID", "CREATE")
        .icon("sphere")
        .contract(&SPHERE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!("radius | diameter: expr; center?: [x,y,z] (numbers in mm or length expressions; default: the origin); operation?: new|join|cut|intersect|new_component (new_component: the new body in a new component under the active one, which stays active; the feature belongs to that component), component_name?: string (with new_component: the component's name; default Component1, Component2…), new_component?: bool (true: as operation new_component; false, in timeline.redefine: take the feature out of the component it started), touching?, keep_removed?: bool (as solid.extrude's), targets?: [body]", feature_common_doc!(all_bodies_touched))),
    CommandSpec::new("solid.torus", "Torus", crate::checked!("solid.torus", prim_torus)).begins_edit()
        .at("SOLID", "CREATE")
        .icon("torus")
        .contract(&TORUS_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!("major, minor: expr (radii); center?: [x,y,z] (numbers in mm or length expressions; default: the origin); operation?: new|join|cut|intersect|new_component (new_component: the new body in a new component under the active one, which stays active; the feature belongs to that component), component_name?: string (with new_component: the component's name; default Component1, Component2…), new_component?: bool (true: as operation new_component; false, in timeline.redefine: take the feature out of the component it started), touching?, keep_removed?: bool (as solid.extrude's), targets?: [body]", feature_common_doc!(all_bodies_touched))),
    CommandSpec::new("solid.wedge", "Wedge", crate::checked!("solid.wedge", prim_wedge)).begins_edit()
        .at("SOLID", "CREATE")
        .icon("wedge")
        .contract(&WEDGE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "length, width, height: expr (the box along x, y, z); ",
            "top_x_min, top_x_max, top_z_min, top_z_max: expr (the x and z spans of the face at y = width, from the corner); ",
            "corner?: [x,y,z] (numbers in mm or length expressions, a world point also with a moved component active; default: the component's origin; in a turned component the sizes and spans run along its own axes, and the reply warns); ",
            "operation?: new|join|cut|intersect|new_component (new_component: the new body in a new component under the active one, which stays active; the feature belongs to that component), component_name?: string (with new_component: the component's name; default Component1, Component2…), new_component?: bool (true: as operation new_component; false, in timeline.redefine: take the feature out of the component it started), touching?, keep_removed?: bool (as solid.extrude's), targets?: [body]",
            feature_common_doc!(all_bodies_touched),
        )),
    CommandSpec::new("solid.cone", "Cone", crate::checked!("solid.cone", prim_cone)).begins_edit()
        .at("SOLID", "CREATE")
        .icon("cone")
        .contract(&CONE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "radius | diameter, height: expr (the base circle, and the top's distance along the axis; a negative height goes the other way); ",
            "top_radius? | top_diameter?: expr (the top circle; default 0: a full cone ending in an apex); ",
            "base?: [x,y,z] (centre of the base circle: numbers in mm or length expressions, a world point also with a moved component active; default: the component's origin); ",
            "axis?: X|Y|Z|[x,y,z] (a world direction; default: the component's own Z, and in a turned component the reply warns); ",
            "references?: as solid.cylinder's (up to two straight edges of the face it stands on with their distances, or one circle with an offset; with a numeric base only); ",
            "operation?: new|join|cut|intersect|new_component (new_component: the new body in a new component under the active one, which stays active; the feature belongs to that component), component_name?: string (with new_component: the component's name; default Component1, Component2…), new_component?: bool (true: as operation new_component; false, in timeline.redefine: take the feature out of the component it started), touching?, keep_removed?: bool (as solid.extrude's), targets?: [body]",
            feature_common_doc!(all_bodies_touched),
        )),
    CommandSpec::new("solid.fillet", "Fillet", crate::checked!("solid.fillet", fillet)).begins_edit()
        .at("SOLID", "MODIFY")
        .icon("fillet")
        .key("F")
        .from_selection(super::model_selection::blend_edges)
        .contract(&FILLET_CONTRACT)
        .output(output_schema_for::<FilletResult>)
        .params(concat!(
            "edges?: [[x,y,z] point on edge | {body, index}], faces?: [point or face name] (round each face's boundary edges); ",
            "between_faces?: [point or face name, point or face name] (pick two faces of one solid without faces, edges, edge_radii or tangent_chain: true. Saves shared edges, or replaces one straight chamfer between flat faces with a constant exact round and saves the supports and chamfer); ",
            "radius: expr (required except with type: two_distance or full_round); ",
            "type: full_round takes three flat faces on one solid in order: side, end to round, parallel side. The sides set the radius. Omit edges, between_faces and all size and edge options; ",
            "tangent_chain?: bool (omit for full_round, default false with between_faces, true otherwise: each picked edge's tangent chain is rounded with it; false: exactly the picked edges); ",
            "body?: the body the edges are on (without it, each point is looked up on every placed body, shown or hidden, and a point on edges of 2 bodies is refused, naming them); ",
            "type?: constant|curvature (alias g2: matches the curvature of both faces, including along a closed spline edge or between lofted spline faces, with the same section area as a circular round between planes. The radius sets the equivalent circular setback. Exact fit only)|chord (radius is the width across)|two_distance (a tangent conic between two face setbacks)|variable (radius at the end nearest start, radius2 at the other; one end may be 0, where the round closes to the corner)|spline (the radius along the edge is a clamped B-spline from the end nearest start: radius is its first control radius, radii the rest, knots its knot vector from 0 to 1; one end may be 0); a variable or spline radius runs along each picked edge's whole tangent chain when tangent_chain is on and the chain has two ends (a chain that closes on itself takes the picked edge alone); ",
            "distance?, distance2?: two positive setback expressions with type: two_distance; flip?: bool swaps their faces; ",
            "radius2?; ",
            "start?: [x,y,z]; ",
            "radii?: [expr, …]; ",
            "knots?: [number, …]; ",
            "mid?: [[position 0…1 from start, radius expr], …] (variable radii between the ends); ",
            "smooth?: bool (smooth instead of straight between the radii); ",
            "corner?: rolling|g2 (rolling, the default: the corners where three blended edges meet are pieces of the rolling ball's sphere, tangent to each blend; a curvature round's corners are always g2 patches, between its own sections; g2: each corner where three or more rounded edges meet, and every edge there is rounded, is set back (1.5 × the radius along each edge unless `setbacks` names it) and filled with a patch meeting the rounds and the faces round it to the second order (curvature-continuous seams, clear of the points where a round's section ends on a face), constant-radius exact fillets only, refused where it cannot be built); ",
            "setbacks?: [{vertex: [x,y,z], distance: expr}, …] (corner setbacks: the corner at the vertex nearest `vertex`, where every edge meeting it is rounded, starts its patch `distance` along each of those edges from the vertex, past where the rounds would meet (past the radius at a square corner), so the rounds blend through a larger patch; one distance for all of a corner's edges; constant-radius exact fillets only; with `corner: g2`, the G2 patch's corners); ",
            "turn?: mitre|swept (where two rounds turn round a sharp, straight, convex side edge square to both on a plane, such as the rounds along a boss's base at its upright edges: mitre, the default, runs them on to meet in a mitre; swept ends them at the side edge and fills the corner with their section revolved about it, a torus; swept takes type: constant, corner: rolling, no setbacks and fit: exact or reduce, and is refused with the reason where the rounds are unequal or the side edge is concave, curved or tangent); ",
            "fit?: exact|reduce|taper (exact, the default: a radius too large for the geometry around the edges is refused, naming the largest that fits; keep_edge is kept for older scripts: the same as exact; reduce: where it doesn't fit it is reduced to the largest that does, one radius for edges sharing a face; the smallest used is returned as `radius_applied`, each edge's as `radii_applied: [{edge: [x,y,z], radius}]`, and noted in the feature's warning; taper: along each straight edge between planar faces where it doesn't fit, the radius follows the room there as a smooth spline, down to 0 where a face closes to a point, noted in the feature's warning); ",
            after_doc!(),
            feature_common_doc!(),
        )),
    CommandSpec::new("solid.chamfer", "Chamfer", crate::checked!("solid.chamfer", chamfer)).begins_edit()
        .at("SOLID", "MODIFY")
        .icon("chamfer")
        .from_selection(super::model_selection::blend_edges)
        .contract(&CHAMFER_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "edges?: [[x,y,z] | {body, index}], faces?: [point or face name] (chamfer each face's boundary edges); ",
            "distance: expr; ",
            "tangent_chain?: bool (default true: each picked edge's tangent chain is cut with it; false: exactly the picked edges); ",
            "distance2?: expr (along the second face) | angle?: expr (from the first face); ",
            "edge_distances?: [expr] (each picked edge's own distance, in the order of edges; equal chamfers with tangent_chain: false); ",
            "flip?: bool (which face is first: by default the one facing up most); ",
            "body?: the body the edges are on (without it, each point is looked up on every placed body, shown or hidden, and a point on edges of 2 bodies is refused, naming them); ",
            after_doc!(),
            feature_common_doc!(),
        )),
    CommandSpec::new("solid.combine", "Combine", crate::checked!("solid.combine", combine)).begins_edit()
        .at("SOLID", "MODIFY")
        .icon("combine")
        .contract(&COMBINE_CONTRACT)
        .output(output_schema_for::<CombineResult>)
        .params(concat!(
            "target: body; ",
            "tools: [body]; ",
            "operation?: join|cut|intersect; ",
            "touching?: separate|one_body (what a join makes of pieces that share no face: separate, the default, makes each piece that touches another only along an edge or at a point a body of its own and keeps pieces that touch nothing in one body; one_body keeps every piece in one body); ",
            "keep_tools?: bool; ",
            "offset?: expr (cut only: each tool is grown this far along its faces' outward normals before it cuts, so the cut leaves that clearance round it; negative: shrunk, for a press fit; the tool bodies themselves are not changed; default 0); ",
            "offset_edges?: sharp|round (with offset: sharp, the default, extends the grown faces until they meet; round rounds each edge between two grown faces, convex for a positive offset and concave for a negative one, so with the offset as the radius the clearance is the same everywhere); ",
            "offset_faces?: [[x,y,z] points on tool faces] (with offset: only these faces move, the faces round them extended or trimmed to meet them; the other faces, and tools with none of them, cut as they are; default: every face of every tool); ",
            "offset_radius?: expr (with offset_edges: round: the radius of the rounds, default the offset's size; one too large for the faces round an edge is refused as a fillet's is, naming the largest that fits); ",
            "new_component?: bool (the result goes into a new component; component_name?)",
            feature_common_doc!(),
        )),
    CommandSpec::new("solid.finger_joint", "Finger Joint", crate::checked!("solid.finger_joint", finger_joint)).begins_edit()
        .at("SOLID", "MODIFY")
        .icon("finger_joint")
        .contract(&FINGER_JOINT_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "bodies?: [2 to 32 body names] (default: selected plates, in selection order; the first plate is joined to each later plate in order; failed pairs are unchanged and reported); ",
            "count?: integer 1…64 (default 3; creates 2 × count + 1 segments along the joint line); ",
            "clearance?: length expr (each cut expands by half the clearance on each side along and across the joint; default 0 mm; less than a finger width); ",
            "inverted?: bool (default false; starts with a tab instead of a slot without changing which plate supplies tabs); ",
            "edge_offset?: length expr (default 0 mm; adds this length to each end segment and divides the remainder equally among the other segments); ",
            "name?",
        )),
    CommandSpec::new("solid.pattern.rectangular", "Rectangular Pattern", crate::checked!("solid.pattern.rectangular", pattern_rect)).begins_edit()
        .at("SOLID", "CREATE")
        .icon("pattern_rect")
        .contract(&PATTERN_RECTANGULAR_CONTRACT)
        .output(output_schema_for::<PatternResult>)
        .params(concat!(
            "features: [names or ids] | bodies: [names] | components: [names] | faces: [[x,y,z] | face names] (body?: the faces of a pocket, hole or boss, ",
            "which is copied and cut from or joined to their body); ",
            "body_name_start?: integer >= 0 (default 1); body_name_template?: string template (body or feature copies, join false; {i} starts at body_name_start (default 1); {j} required for multiple new bodies per feature copy; original unchanged); ",
            "dir1: [x,y,z]; ",
            "count1; ",
            "spacing1; ",
            "dir2?, count2?, spacing2?; ",
            "distance1?, distance2?: count_spacing|count_extent|count_total|spacing_extent|count_list (what sets each direction; default count_spacing; ",
            "count_total: count<k> and extent<k>, occupied length including seed width; ",
            "count_extent: count<k> and extent<k>, the distance from the first copy to the last, spacing = extent / (count - 1); ",
            "spacing_extent: spacing<k> and extent<k>, as many copies as fit, none past the extent's end; ",
            "count_list: count<k> and spacing_list<k>); ",
            "extent1?, extent2?: expr (greater than zero; count_total includes seed width); ",
            "reference1?, reference2?: To Object for features and bodies (straight edge, planar face or plane) with quantity; ",
            "offset1?, offset2?: length back from the reference along the direction (default zero); ",
            "copy_at_end1?, copy_at_end2?: bool (spacing_extent: one more copy exactly at the extent's end when the spacing doesn't divide it, so only the last gap is shorter); ",
            "spacing_list1?, spacing_list2?: [expr] (count_list: the gaps between neighbours, each greater than zero, used in turn and from the start again: ",
            "[10, 20, 30] with count 5 puts copies at 10, 30, 60 and 70; centred, out from the original on both sides); ",
            "alignment?, alignment2?: left|center|right (default right; counts include the original); ",
            "reversed?, reversed2?: bool (Flip); ",
            "join?: bool (join the bodies copied from and their copies where they touch or overlap; copies that touch nothing stay bodies of their own; default false); ",
            "skip?: [instance numbers] omits whole placements; skip_members?: [[instance, feature name or ID, zero-based member]] omits individual openings (features and bodies only; 1 is the original and always stays, 2 is the first copy; numbers advance along direction 2 before direction 1). Saved placement steps and stable member identities can be sent back unchanged",
            feature_common_doc!(),
        )),
    CommandSpec::new("solid.pattern.circular", "Circular Pattern", crate::checked!("solid.pattern.circular", pattern_circ)).begins_edit()
        .at("SOLID", "CREATE")
        .icon("pattern_circ")
        .contract(&PATTERN_CIRCULAR_CONTRACT)
        .output(output_schema_for::<PatternResult>)
        .params(concat!(
            "features: [names or ids] | bodies: [names] | components: [names] | faces: [[x,y,z] | face names] (body?: the faces of a pocket, hole or boss, ",
            "which is copied and cut from or joined to their body); ",
            "body_name_start?: integer >= 0 (default 1); body_name_template?: string template (body or feature copies, join false; {i} starts at body_name_start (default 1); {j} required for multiple new bodies per feature copy; original unchanged); ",
            "axis: X|Y|Z | construction axis name (followed when edited) | {origin, dir} (origin coordinates may be length expressions; the pattern follows them) | {edge|face: [x,y,z]} (a straight or circular edge, or a cylinder, cone or torus face: about its axis, followed as the model changes) | {sketch, curve} (a line of a sketch, followed as the sketch changes); ",
            "count; ",
            "angle? (default 360 deg; partial arcs include both ends); ",
            "alignment?: left|center|right (default right; original stays fixed); ",
            "reversed?: bool (Flip; selects the extra side for even centered counts); ",
            "join?: bool (join the bodies copied from and their copies where they touch or overlap; copies that touch nothing stay bodies of their own; default false); ",
            "skip?: [instance numbers] omits whole placements; skip_members?: [[instance, feature name or ID, zero-based member]] omits individual openings (features and bodies only; 1 is the original and always stays, 2 is the first copy). Saved placement steps and stable member identities can be sent back unchanged",
            feature_common_doc!(),
        )),
    CommandSpec::new("solid.pattern.path", "Pattern on Path", crate::checked!("solid.pattern.path", pattern_path)).begins_edit()
        .at("SOLID", "CREATE")
        .icon("pattern_path")
        .contract(&PATTERN_PATH_CONTRACT)
        .output(output_schema_for::<PatternResult>)
        .params(concat!(
            "features: [names or ids] | bodies: [names]; ",
            "body_name_start?: integer >= 0 (default 1); body_name_template?: string template (body or feature copies, join false; {i} starts at body_name_start (default 1); {j} required for multiple new bodies per feature copy; original unchanged); ",
            "path_sketch: sketch; ",
            "path: [curve ids in order]; ",
            "path_body?: body name; path_edges?: [points on its edges] (the path is a chain of that body's edges, instead of a sketch's curves, starting at the chain's end nearest the first point, or a closed chain at its point nearest the first point); ",
            "count; ",
            "spacing (between instances) | distance (first to last) | even_spacing: true (fill the remaining path or one closed lap); ",
            "start?: expr (start point: how far along the path the original sits, the copies measured on from there; default 0, the path's start) | start_fraction?: expr (the start point as 0…1 of the path's length, kept as the path changes); ",
            "orientation?: identical (copies keep the original's orientation, the default)|path (copies turn with the path, keeping the original's relation to it); ",
            "spacing_measured?: along_path (the default)|straight (the straight distance between neighbours' starts on the path, as a chain's links on their pins; with orientation path each copy lies along the line to the next); ",
            "flip?: bool (run from the path's other end); ",
            "skip?: [instance numbers] omits whole placements; skip_members?: [[instance, feature name or ID, zero-based member]] omits individual openings (features and bodies only; 1 is the original and always stays, 2 is the first copy). Saved placement steps and stable member identities can be sent back unchanged",
            feature_common_doc!(),
        )),
    CommandSpec::new("solid.mirror", "Mirror", crate::checked!("solid.mirror", mirror)).begins_edit()
        .at("SOLID", "CREATE")
        .icon("mirror")
        .contract(&MIRROR_CONTRACT)
        .output(output_schema_for::<MirrorResult>)
        .params(concat!(
            "features: [names or ids] | bodies: [names] (combine?: join with the original; placements?: [[occurrence ids]] one per body to pick exact placements); ",
            "plane: XY|XZ|YZ|construction plane name or id|{face, body?, index?, path?, fixed?}|{origin, normal}|{origin, x_dir, y_dir} (follows a picked face, a construction plane or length expressions in an explicit origin) | ",
            "components: [component or occurrence names] places whole components again as their mirror image (as?: instance|opposite_hand; symmetry?: auto|X|Y|Z; follow?: bool; see component.mirror)",
            feature_common_doc!(),
        )),
    CommandSpec::new("solid.hole", "Hole", crate::checked!("solid.hole", hole)).begins_edit()
        .at("SOLID", "CREATE")
        .icon("hole")
        .key("H")
        .contract(&HOLE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "position: [x,y,z] (numbers, or length expressions the hole follows) on a face of a body: the hole starts at that face, its depths are measured from it, and material above it (a body over it, a taller wall beside it) is left standing; an outside position with a direction and a depth or to moves along the direction to the first face hit, and depths including cb_depth are measured from that face (the reply says how far it moved); a position on no face is otherwise refused; or {point: [x,y,z], face: name, body: name}, a place picked on a named face before a change that moved it: the hole starts straight across from it on the face as it is now; from_position?: bool (default false; start at position itself, measuring depths from there, with no run-on above it; give a direction, and omit to; refused when position is already on a face) | sketch + points: [sketch point ids] (one hole each, perpendicular to the sketch, into the material on whichever side of the sketch plane it is) | sketch alone (every sketch point: standalone points and circle centres); ",
            "flip?: bool (sketch points: drill to the other side); ",
            "single?: bool (with one sketch point: a Single hole that follows the point, drilled into the face there); ",
            "direction?: [x,y,z], each a number or an expression with no unit (\"-sin(t)\") the hole follows as the parameters change (default: into the face, against its outward normal; where faces of several bodies meet there, the face of a body in `targets`; one that leaves the face is kept: the hole removes nothing and says so; ignored with sketch points unless single); ",
            "diameter | thread (a tapped hole: any thread the thread service reads that has an internal side, drilled with the service's drill: the standard's table drill (ISO 2306 for ISO metric, UNC, UNF, G and Rp; the federal handbook H28's for classes 1B and 2B nearest 75% of thread for the Unified series; the Pg rule), else the thread's internal minor diameter to 0.001 mm, a taper thread's at its small end; a `diameter` given with it chooses another drill, one the thread takes as its standards give it: the drilled hole is the internal thread's minor diameter, so within the minor diameter limits of `thread_class` where the class gives them (M8 in 6H: 6.647 to 6.912 mm, ISO 965-1), else from the thread's basic minor diameter to the service's drill (M8: 6.647 to 6.8 mm), a taper thread's from its drill to its minor diameter at the gauge plane) | clearance: \"M6\", or a text parameter or words expression that comes to one, which the hole follows while its diameter is the table's, with fit?: close|normal|loose (ISO 273); ",
            "allowance?: length expr (default none; may be negative: added to the diameter the hole has without it, the given one, the clearance's or the thread's drill, so one parameter can make every hole a printer's allowance larger while it stays an M3 clearance or tapped hole; a recess `head` sizes grows by it too, one given keeps its size; not with modeled); ",
            "head?: \"ISO 4762\" (socket head) | \"ISO 7380-1\" (button head) | \"ISO 10642\" (countersunk head) (with clearance: the recess the screw's head sits in. A cap screw's: a counterbore, so type defaults to counterbore; its diameter is the head's dk plus head_gap each side, its depth the head's k plus head_gap; a cb_diameter or cb_depth given keeps its value. A countersunk head's: a countersink, so type defaults to countersink; 90° unless cs_angle is given, its diameter the head's dk plus head_gap each side, so the head sits head_gap below the face; a cs_diameter given keeps its value; not with a clearance given as a text parameter, which the recess would not follow); ",
            "head_gap?: length (default 0.5 mm; an expression with parameters is kept, so the recess follows them); ",
            "depth? (default through all; measured from the snapped entry face by default, not from `position`: the face it enters, or for a sketch point inside a body the sketch plane; with measure_from: \"position\", from `position` itself along the hole's axis) | to?: [x,y,z] (To Object: drill to that face or point; or {point: [x,y,z], face|edge|vertex: name, body: name}, a place picked there before a change that moved it), or a plane or point the hole follows when it moves: {plane: XY|name} or a plane's name (drills to where the hole's axis meets it; a plane the hole runs along is refused), {construct_point: name} or a sketch point {sketch, point} (drills level with it, along the axis); ",
            "measure_from?: \"entry_face\" (default) | \"position\" (where `depth`, `cb_depth` start: the face the hole enters, or the explicit `position` along the axis, which may then lie above the face (the depths reach that much less far into the material) or inside the body (that much further), with `direction` given for a position off every face; a depth that would end at or above the entry face is refused; `thread_depth` still counts from the wall's entry; with `to` the hole ends at the To Object and cb_depth is still measured from position; among several bodies the entry is the nearest face the axis meets from the position; not with `references`); ",
            "references?: [{edge: [x,y,z] on a straight edge of the face, distance: expr}] (at most two; the centre goes that far from each edge's line, in the face's plane, and follows the edges; with a numeric position only), or [{circle: [x,y,z] on a circle or arc edge, offset?: [x,y] lengths}] (the only reference: the centre goes on the circle's centre, put on the hole's face (the circle may lie at another height), moved X and Y square to its axis (X along world X projected, else world Y), and follows the edge); edge and circle also take {point: [x,y,z], edge: name, body: name}; ",
            "type?: simple|drilled|counterbore|countersink; ",
            "tip_angle?; ",
            "cb_diameter?, cb_depth? (measured from the same place as depth: the snapped entry face by default, `position` with measure_from), bridge?: length (counterbore: two 3D-printing bridge layers this thick below its floor, a slot along X then a square; e.g. 0.2 mm); ",
            "cs_diameter?, cs_angle?, head_clearance?: length (countersink: cylindrical access pocket above the cone, from where the hole starts; e.g. 1 mm); ",
            "far?: {type: counterbore, cb_diameter, cb_depth} | {type: countersink, cs_diameter, cs_angle? (default 90°)} | \"same\" (the type's own counterbore or countersink) (a seat on the far side, cut into the face where the hole comes out of the part for the last time along its axis; needs Through All, or a depth or `to` that ends on that face); ",
            "min_wall?: length over 0 (the least material the hole must leave beside it, under a blind one and between its own holes, e.g. 1.6 mm for a heat-set insert; measured on every rebuild, the hole warns when there is less and is cut all the same; default: not measured); ",
            "thread?: the tapped thread's designation as the thread service reads it, of any of its series: \"M6\", \"M7x0.9\", \"1/4-20 UNC\", \"1/4-32 UNEF\", \"1/4-20 BSW\", \"G 1/4\", \"Rp 1/4\", \"Rc 1/4\", \"1/4-18 NPT\", \"Pg 9\", \"Tr20x4\", \"1/2-10 ACME\", or a custom thread off the standards' lists, \"Custom <d>x<P>x<angle>\" for a V (20 to 90 degrees) or \"Custom <symbol><d>x<P>\" for Tr, Acme, S, Butt or Square, in mm (\"Custom 10x1.5x60\", \"Custom Tr20x2.5\"), drilled to its basic minor diameter (cosmetic unless modeled; a designation without a class suffix: the class is `thread_class`); ",
            "series?: the series the thread is of, by its key (iso_metric_coarse, iso_metric_fine, mj, unc, unf, unef, un_constant_pitch, uns, unj, npt, nptf, npsm, npsl, npsh, bspp_g, bspt_r, pg, acme, stub_acme, trapezoidal, square, buttress_metric, buttress_inch, whitworth_bsw, whitworth_bsf, ba, knuckle, sti_inch, sti_metric, camera_filter, custom) or the catalogue's name for it (\"UNC\", \"Whitworth BSW\", \"Custom\"); with it the designation must name a thread of that series; needs thread; ",
            "hand?: right|left (the tapped thread's hand; default right; needs thread); ",
            "thread_class?: the tapped thread's tolerance class, saved for drawings, bounding a `diameter` given (within its minor diameter limits) and, with modeled, the size the thread is made at (the middle of its tolerances): one of the internal classes the thread service gives the thread (ISO metric: 4H, 5G, 5H, 6G, 6H, 7G, 7H, 8G or 8H where ISO 965 gives the size them; Unified: 2B and 3B, and 1B for UNC and UNF from 1/4 in; Acme: 2G, 3G, 4G and, from 1/2 in, 2C to 6C); a G or Rp hole takes internal, the one tolerance its standard gives it (ISO 228-1, ISO 7-1), with no class letter, made at its middle when modelled; a thread the service gives no class (Rc, NPT, Pg, BA, the knuckle thread) takes none; empty for none; needs thread); thread_depth?: positive length independent of drill depth (default: full useful cylindrical wall; a depth past the wall it reaches threads that whole wall, with a warning); ",
            "modeled?: bool (needs thread: the tapped thread cut into the wall as solid.thread's modelled one, the hole drilled at the thread's minor diameter (the middle of thread_class's limits, else the basic one), its drill point where the tap drill's is (a taper thread's hole stays at its drill), then the groove between its teeth, the thread service's (at the middle of the class with one); a knuckle thread is refused, its round form being no polygon: it is cosmetic only; default false: listed only); ",
            "ease_out?: expr|standard|short (modelled tapped threads: the inner end, towards the bottom, fades out over this length, ISO 3508's runout, standard 2.5 P, short 1.25 P; without it the groove stops square at thread_depth, or clear of a blind hole's bottom); ",
            "targets?: [body] (the bodies to drill; holes at the points of a sketch on a body's face default to that body, found along the holes' direction on it alone; explicit targets or participants override, [\"*\"] every body); ",
            "body?: body name (the body `position` was picked on, read in that body's frame; with no `targets`, `target_features` or `participants` it is the only body drilled; when those given leave it out it is refused); ",
            "old_surface_start?: bool (sketch points: a point inside a body starts the hole at the body's surface whatever plane the sketch lies on, as designs saved before #11538 drilled; set on those holes, keeps them as they were when edited); ",
            "mirror_outward?: bool (a direction that leaves the face the hole starts on is mirrored into it, as designs saved before an explicit direction was kept drilled; set on those holes, keeps them as they were when edited)",
            feature_common_doc!(),
        )),
    CommandSpec::new("solid.pipe", "Pipe", crate::checked!("solid.pipe", pipe)).begins_edit()
        .at("SOLID", "CREATE")
        .icon("pipe")
        .contract(&PIPE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!("path_sketch: sketch; path: [curve ids in order]; path_body?: body name; path_edges?: [points on its edges] (the path is a chain of that body's edges, instead of a sketch's curves); diameter: expr; wall?: expr (hollow); operation?: new|join|cut|intersect|new_component (new_component: the new body in a new component under the active one, which stays active; the feature belongs to that component), component_name?: string (with new_component: the component's name; default Component1, Component2…), new_component?: bool (true: as operation new_component; false, in timeline.redefine: take the feature out of the component it started), keep_removed?: bool (a cut only: each body the cut takes material from also gives a new body of that material; default false), targets?", feature_common_doc!(all_bodies_touched))),
    CommandSpec::new("solid.bounding_solid", "Bounding Solid", crate::checked!("solid.bounding_solid", bounding_solid)).begins_edit()
        .at("SOLID", "CREATE")
        .icon("bounding_solid")
        .contract(&BOUNDING_SOLID_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "bodies?: [names] (default: all); ",
            "margin?: expr; ",
            "margins?: [-X, +X, -Y, +Y, -Z, +Z] exprs (a margin per side instead of margin; negative sets a side into the bodies); ",
            "component?: id or name (instead of `bodies`: an envelope of that component, a box around every body placed inside it, its subcomponents' at any depth and every placement, in its own axes; the box is added to that component, so it moves with it, and is built again when a part inside it moves. inspect.clearance and inspect.interference leave envelopes out unless named, and `envelopes: true` there checks each envelope instead of its contents)",
            feature_common_doc!(),
        )),
    CommandSpec::new("solid.scale", "Scale", crate::checked!("solid.scale", scale)).begins_edit()
        .at("SOLID", "MODIFY")
        .icon("scale")
        .contract(&SCALE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params("bodies: [names]; factor: expr | factors: [x, y, z] exprs; origin?: [x,y,z]"),
    CommandSpec::new("face.delete", "Delete Face", crate::checked!("face.delete", delete_face)).begins_edit()
        .at("SOLID", "MODIFY")
        .icon("delete_face")
        .contract(&DELETE_FACE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "faces: [[x,y,z] points on the faces, or face names from model.faces]; ",
            "body?; ",
            "heal?: bool (default true closes the gap. Select every round in a tangent chain to restore straight or circular sharp edges. An open chain must end on planar faces. With false, the gap stays open and the remaining faces form a surface body)",
        )),
    CommandSpec::new("solid.offset_face", "Offset Face", crate::checked!("solid.offset_face", offset_face)).begins_edit()
        .at("SOLID", "MODIFY")
        .icon("offset_face")
        .contract(&OFFSET_FACE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!("faces: [[x,y,z] points on faces (planar or curved), or face names from model.faces]; distance: expr (positive: outward; on a surface body, the way the face's normal points); body?", feature_common_doc!())),
    CommandSpec::new("solid.transform_face", "Transform Face", crate::checked!("solid.transform_face", transform_face)).begins_edit()
        .at("SOLID", "MODIFY")
        .icon("move")
        .contract(&TRANSFORM_FACE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!("face: [x,y,z] or name from model.faces; body?; translate?: [dx,dy,dz]; axis?: X|Y|Z|[x,y,z]; origin?: [x,y,z]; angle?: expr", feature_common_doc!())),
    CommandSpec::new("solid.thread", "Thread", crate::checked!("solid.thread", thread)).begins_edit()
        .at("SOLID", "CREATE")
        .icon("thread")
        .contract(&THREAD_CONTRACT)
        .output(output_schema_for::<ThreadFeatureResult>)
        .params(concat!(
            "face: [x,y,z] on a cylindrical face OR faces: [{body, point:[x,y,z]}, ...] (1 to 1024 selected faces of the same component in one Thread feature; every plural face requires its body identity; exact world body names or unambiguous definition names; do not combine with face); ",
            "single_face_selection?: bool (default false; true requires exactly one entry in faces and keeps single-face replacement when editing); ",
            "shared options apply to every face, automatic size fits each independently; ",
            "cosmetic replies include threads for faces and retain thread as the first; ",
            "series?: the thread's series, by its key (iso_metric_coarse, iso_metric_fine, mj, unc, unf, unef, un_constant_pitch, uns, unj, npt, nptf, npsm, npsl, npsh, bspp_g, bspt_r, pg, acme, stub_acme, trapezoidal, square, buttress_metric, buttress_inch, whitworth_bsw, whitworth_bsf, ba, knuckle, sti_inch, sti_metric, camera_filter, custom) or the catalogue's name for it (\"UNC\", \"Whitworth BSW\", \"Stub Acme\", \"Custom\"); without a designation the face is sized from the series' catalogue sizes (custom lists none: it needs its designation); with one the designation must name a thread of that series (default: the series the designation names, else iso_metric_coarse); ",
            "class?: the thread's tolerance class: one the thread service gives the thread on the face's side (a shaft's 6g or 2A, a hole's 6H or 2B); a modelled thread is made at the middle of its tolerances, a cosmetic one carries it for drawings; a class the designation writes after the size (\"1/4-20 UNC-2A\", \"M8x1-6g\") is its class too, and the two must agree; a side whose standard gives it one tolerance with no class letter takes it as internal or external (a G or Rp hole: internal), none for a taper thread; a thread the service gives no class takes none; needs designation; ",
            "designation?: the size, as the thread service reads it, of any series, kept as given: metric \"M8\", \"M8x1\", a custom \"M7x0.9\", \"M16xPh3P1.5\" (lead 3, pitch 1.5), \"M8x1-LH\" (left-handed); Unified \"1/4-20 UNC\", \"1/4-20 UNC-2A\" (with its class), \"#10-32 UNF\", \"0.390-27 UNS\"; Whitworth \"1/4 BSW\" or \"1/4-20 BSW\", \"7/32 BSF\", \"2BA\"; pipe \"G 1/2\", \"R 1/2\" (external taper), \"Rc 1/2\" (internal taper), \"Rp 1/2\" (internal parallel), \"1/2-14 NPT\", \"Pg 9\"; power \"Tr20x4\", \"Tr40x14(P7)\", \"1/2-10 ACME\", \"1/2-10 Stub ACME\", \"S20x4\", \"2.5-8 BUTT\"; the knuckle thread \"Rd 40 x 1/6\" (cosmetic only: its round form is no polygon to cut); a custom thread off the standards' lists, series custom, \"Custom <d>x<P>x<angle>\" in mm and degrees for a V (a symmetric V, ISO 68-1's construction at 20 to 90 degrees), or \"Custom <symbol><d>x<P>\" in mm for Tr (30 degrees, ISO 2904), Acme (29 degrees, ASME B1.5), S (3/30 degree buttress, DIN 513), Butt (7/45 degree buttress) or Square, in any case (\"Custom 10x1.5x60\", \"Custom Tr20x2.5\", \"Custom Acme25.4x5.08\"), no class, its hand and starts this command's — a taper thread starts at a free end (the pipe end or the hole mouth) with its standard diameter there, and an external one runs its standard length unless `length` or `up_to` says otherwise (default: the size of the series that fits the face, from its catalogue sizes: a shaft the size whose major diameter is nearest, a hole the size whose major diameter it is (a 12 mm hole is M12) or else the size whose drill is nearest; a face past the series' largest size takes the sizes its family lists beyond it at their coarsest pitch, ISO 261's for ISO metric (a 100 mm shaft is M100x6, a 150 mm one M150x8, up to M300); a face past every size is refused); ",
            "hand?: right|left|both (default right; both: a right- and a left-handed groove crossing); ",
            "old_auto_size?: bool (an automatic size keeps the rule of designs saved before a hole was sized by its nominal diameter: a 12 mm hole is M14; set on those threads, keeps them as they were when edited); ",
            "steep_flank?: start|end (buttress threads only: the series buttress_metric and buttress_inch, and a custom S or Butt profile; default end: the steep flank of the screw's teeth faces the thread's end, the way its axis points); ",
            "starts?: 1..8 (lead = starts x pitch: that many grooves, each a turn's starts-th further round; a designation that gives the lead gives the starts); ",
            "ease_out?: expr|standard|short (modelled threads: the inner end, away from where the thread starts, fades out over this length (shorter than a turn too), its section moving out of the material as it turns; standard 2.5 P, short 1.25 P per ISO 3508; it lies past the full-form length, up to a shoulder's clearance; at a free end, inside the face; without it the groove stops square there, ending in its own profile; the start never fades: it runs off its free end, plain or chamfered (`tip`)); ",
            "tip?: none|start|end|both (any thread, cosmetic or modelled: start or end chamfers only the start or far end respectively, which must be free. Both chamfers each free end the thread reaches; on a shaft ISO 4753's chamfered end, the last teeth tapering into the cone, in a hole a countersunk entry; chamfer_angle?: angle expr to the axis, default 45 deg; chamfer_depth?: expr, radial, on a shaft from the major diameter, in a hole from the minor; default for a metric shaft down to the external minor diameter d3 = d - 1.226869 P (ISO 724), the largest ISO 4753 allows, for every other thread as far past its root in proportion to its depth (1.226869 / 1.082532 of it)); ",
            "extent?: full|length|up_to (default: length when `length` is given, up_to when `up_to` is, else full: the whole face); ",
            "length?: expr (from where the thread starts: the end it starts at, or `offset` in from it); ",
            "offset?: length expr (default 0: how far in from the end it starts at (`from`) the thread starts, leaving that much of the face plain, a lead-in on a bolt or a plain stretch below a hole's mouth; `length` and `up_to` are measured from there, a length past the face's far end stops there, and the runout stays at the inner end; 0 or more and shorter than the face; not with `tip: start`, whose chamfer needs a free end, and not on a taper pipe thread, whose standard diameter is set at the pipe's end or the hole's mouth); ",
            "up_to?: [x,y,z] (a point, such as on a shoulder face: the thread runs to its place along the axis) | plane name or {origin, normal} (to where the plane crosses the axis); ",
            "from?: [x,y,z] near the end of the face the thread starts at (default: the face's only free end, the one with no material past it; else the end the `face` point lies within a third of the face of; a pick in the middle of a face whose ends are alike is refused); ",
            "modeled?: bool (default false; the face is first set to the thread's own size, a shaft's to its major diameter and a hole's to its minor, the middle of the class's limits with a class, else the basic size (a taper thread's shaft thinner than its pipe, its major diameter, is set to the pipe and its hole wider than its tap drill to the drill, so its crests follow its taper; a thicker pipe or a narrower hole stays as it is), and the thread service's groove of the series, at the middle of the class with one, is cut there; a knuckle thread is refused: its round form is no polygon); ",
            "to_bottom?: bool (modelled internal threads, default false: at a blind hole's bottom the groove runs down to the bottom, its last turn trimmed at the bottom's plane, rather than stopping clear of it, as a printed part wants; a square end only, not with `ease_out`; a bottom that rises back along the hole, or one the kernel can't check, keeps the stop clear of it and the reply's warning says so); ",
            "clearance?: length expr (modelled threads, default 0: the whole thread profile moves this far away from the material, radially, so a printed bolt and nut fit: a hole's thread grows by it, a shaft's shrinks by it, pitch and flanks unchanged; 0.1 to 0.2 mm suits most FDM printers; less than the thread's depth; not on a taper pipe thread); ",
            "continuous_flanks?: bool (default true; false keeps the historical half-turn faces and groove-before-chamfer construction); ",
            "start_on_face?: bool (default true: a modelled groove on the side of a Cylinder or of an extruded sketch circle starts on the frame that cylinder was built on, round the axis on its y axis and along it at the end its axis starts from, so it turns with the part; any other face, such as an imported one, keeps the start on the world axes; false keeps the start older designs have, on the world axes); ",
            "cone_tip?: bool (default true: chamfered ends are cut as a Chamfer of the threaded rim cuts them; false keeps the ring older designs cut them with, and their faces). Cosmetic: the model is unchanged, model.threads lists it. Modeled: cuts the thread profile into the body: past a free end the groove runs out a pitch into the air (or through a chamfer); ",
            "at a shoulder, a head or a blind hole's bottom it stops with its section clear of it, never cutting into it; ",
            "the face is set to the thread's size with the kernel's face move, so what opens in it (a cross hole, a slot) stays open: a 6.2 mm shaft threaded M6 is an M6 shaft, a 12 mm hole threaded M12 is narrowed to M12's minor diameter; a face that can't be set to it is refused, saying why",
        )),
    CommandSpec::new("solid.shell", "Shell", crate::checked!("solid.shell", shell)).begins_edit()
        .at("SOLID", "MODIFY")
        .icon("shell")
        .contract(&SHELL_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .from_selection(super::model_selection::body_faces)
        .params(concat!(
            "faces: [[x,y,z] points on the faces to remove, or face names from model.faces; none: a closed hollow body]; ",
            "thickness: expr; ",
            "direction?: inside|outside|both; ",
            "tangent_chain?: bool (also open faces joined smoothly to the picked ones); ",
            "body? (needed with no faces when there are several bodies)",
            feature_common_doc!(),
        )),
    CommandSpec::new("solid.draft", "Draft", crate::checked!("solid.draft", draft)).begins_edit()
        .at("SOLID", "MODIFY")
        .icon("draft")
        .contract(&DRAFT_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .from_selection(super::model_selection::body_faces)
        .params(concat!(
            "faces: [[x,y,z] points, or face names from model.faces]; angle: expr; neutral: XY|XZ|YZ|plane name|{origin, normal}; ",
            "pull?: [x,y,z] (default: neutral plane normal); body?; ",
            "tangent?: bool (default false). Set true to fill undercuts from the reflect lines to the neutral plane. ",
            "Select a sphere, a ring torus about the pull axis, or a cylindrical face of a convex extrusion across the pull. ",
            "The pull must be perpendicular to the plane. Use 0° for the silhouette or a positive angle below 90° for a taper",
            feature_common_doc!(),
        )),
    CommandSpec::new("construct.plane.offset", "Offset Plane", crate::checked!("construct.plane.offset", plane_offset)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("plane")
        .contract(&OFFSET_PLANE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "attachment?: as sketch.create (applied after reverse); base: XY|XZ|YZ|construction plane name or id, a planar face {face: [x,y,z], body?, index?, path?} (the plane's origin at the face's middle), or a sketch {sketch: id or name} (its plane, the origin at the middle of its geometry); ",
            "offset: expr, or through: a point ref (vertex, sketch point, construction point) the plane goes through, parallel to base; ",
            "centred?: bool (a face base: false keeps the origin where the world origin falls on the face, as older Offset Planes have it); ",
            "reverse?: bool (Reverse normal: the plane faces the other way, in the same place; default false); ",
            "name?",
        )),
    CommandSpec::new("construct.plane.at_angle", "Plane at Angle", crate::checked!("construct.plane.at_angle", plane_angle)).begins_edit()
        .at("SOLID", "CONSTRUCT")
        .icon("plane_angle")
        .contract(&PLANE_AT_ANGLE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "attachment?: as sketch.create (applied after reverse); base?: XY|XZ|YZ|construction plane name or id, or a planar face {face: [x,y,z], body?, index?, path?}. Without base the plane goes through the axis. At 0 degrees: XY brought onto an origin, construction or {origin, dir} axis (XZ when the sine of the angle to vertical is at most 1e-6); an adjacent flat face along a straight edge; perpendicular to the sketch for a 2D sketch line. Other picks need base; ",
            "axis: X|Y|Z|construction axis name (followed: the plane moves with the axis)|{origin, dir} (origin: [x,y,z] of numbers or length expressions, followed as the parameters change) | {edge|face: [x,y,z]} (a straight or circular edge, or a cylinder, cone or torus face: about its axis, followed as the model changes) | {sketch, curve} (a line of a sketch, followed as the sketch changes); ",
            "angle: expr; ",
            "direction_only?: bool (default false: turn about the axis as a line; true: project the axis direction onto base and turn about the line through pivot, or the base origin); ",
            "pivot?: point ref (only with direction_only; vertex, sketch point, construction point); ",
            "through_axis?: bool (with a base, default false: the base turns about the axis where it is; true: the base is first brought onto the axis, so the plane goes through it even when it is off the base; not with direction_only); ",
            "reverse?: bool (Reverse normal: the plane faces the other way, in the same place; default false); ",
            "name?",
        )),
    CommandSpec::new("solid.split_face", "Split Face", crate::checked!("solid.split_face", split_face)).begins_edit()
        .at("SOLID", "MODIFY")
        .icon("split_face")
        .contract(&SPLIT_FACE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "faces: [[x,y,z] points on the faces to split, or face names from model.faces]; body? or face_bodies?: [one body name per face]; and the splitting tool: plane: XY|XZ|YZ|plane name|{origin, normal} — or tool: {body, point} (a face of a body, its surface extended) — or sketch: id or name (its curves, along the sketch's normal; each curve on its own, an open one extended past its ends) and loops?: bool (default false: true joins the curves end to end first, so a closed loop cuts along itself only); with sketch also wires?: [3D curve ids] (its 3D curves instead of its planar ones, each on its own, an open one extended along its end tangents; default: the planar curves, or every 3D curve of a sketch with no planar curves) and direction?: [x,y,z] (the sweep; default: the sketch's normal for planar curves, the mean normal of the faces at each 3D curve, where a closed curve on the faces cuts them along itself only; a direction given sweeps it through all of the faces, the far side of a cylinder too; a direction along the face all the way along a 3D curve is refused)",
            feature_common_doc!(),
        )),
    CommandSpec::new("solid.split_body", "Split Body", crate::checked!("solid.split_body", split_body)).begins_edit()
        .at("SOLID", "MODIFY")
        .icon("split_body")
        .contract(&SPLIT_BODY_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "body: name; more_bodies?: [names] (further bodies split with the same tool, each by a split of its own in the timeline, all in one undo step; all are split or none); keep_name_at?: [x,y,z] world point on or inside the piece that should keep the original body's name (default: the largest piece, or the part inside a solid that cuts whole); ",
            "trim_planes?: [planes] (one or more, timeline.redefine also accepts {saved_plane: zero-based index} to reuse a plane of the edited split), ",
            "trim_piece?: {sides: [bool], at?: [x,y,z]} (keep the piece on the chosen side of each plane, true for positive; at distinguishes disconnected pieces in the body's frame; omit trim_piece to split into all pieces) — or ",
            "plane: XY|XZ|YZ|plane name|{origin, normal} — or tool: {body, point} (a face of a body, its surface extended), tool_plane?: bool (default false; true uses only that face's infinite plane and follows the face), tool_sheet?: extended|faces|body (body: the whole tool body as it is, a surface body or a solid; a solid leaves the part inside it and the rest), tool_bodies?: [names], tool_body_features?: [id|name] (upstream features whose live bodies cut whole) — or sketch: id, line?: curve id, curves?: [curve ids] (sketch curves joined end to end into one chain, swept along the sketch's normal through the body, open ends continued along their tangents past it; one straight line splits as its plane), extend?: bool (default true; false cuts with the curves as drawn, refused where they do not cut through), whole_curves?: bool (default true: each run of spans of one spline or ellipse cuts as one face; false: a face per span, as splits saved before it keep)",
            feature_common_doc!(),
        )),
    CommandSpec::new("solid.press_pull", "Press Pull", crate::checked!("solid.press_pull", press_pull)).begins_edit()
        .contract(&PRESS_PULL_CONTRACT)
        .output(output_schema_for::<PressPullResult>)
        .at("SOLID", "MODIFY")
        .icon("presspull")
        .key("Q")
        .from_selection(super::model_selection::one_face)
        .params(concat!(
            "face: [x,y,z] and distance: expr (positive adds material, negative cuts), or edges: [[x,y,z]…] and distance (a fillet); ",
            "body?: the body the face or edges are on (for edges, as for solid.fillet); ",
            "face_body?: the body a flat face is on, used when body is omitted",
        )),
    CommandSpec::new("solid.move", "Move/Copy", crate::checked!("solid.move", move_bodies)).begins_edit()
        .at("SOLID", "MODIFY").icon("move").key("M")
        .contract(&MOVE_CONTRACT).output(output_schema_for::<MoveResult>)
        .params(concat!(
            "bodies: [names]; ",
            "translate?: [x,y,z] (length exprs or numbers, applied after rotation); ",
            "axis?: [x,y,z] (default: world Z with origin, else the body's component's Z, world Z at the root); ",
            "about?: {edge|face: [x,y,z], body?} (the edge or round face the turn is about, kept as a reference so the turn follows it when an earlier step moves the body; axis gives the turn's sense, and with origin the line used when the edge is not found); ",
            "angle?: angle expr; ",
            "origin?: [x,y,z] (length exprs or numbers in world coordinates; default: the body's component's origin, the world origin at the root); ",
            "follow_bodies?: bool (with origin and angle: origin belongs to the bodies, so the turn keeps its place relative to the centre of their bounding box when an earlier step moves them; not used with about, with an origin written with parameters, or when components, placements or bodies of several frames move); ",
            "matrix?: rigid row-major 3x4 or 4x4, flat or rows (instead of translate/axis/angle/origin); ",
            "tolerance?: matrix rotation tolerance (default 1e-9, at most 1e-3); ",
            "copy?: bool (default false; true keeps originals and transforms copies); ",
            "carry?: [construction names or ids] (also moved with the bodies, e.g. a Center Pole at fixed points); ",
            "leave?: [construction names or ids] (built on the bodies but left where they are); ",
            "occurrences?: [occurrence paths, root first] (only with copy: copies each component independently and transforms the copies in world space; reply lists them in occurrences)",
            feature_common_doc!(),
        )),
];

/// Where an extrude starts and which way is positive: a point inside the (first) profile or
/// face, and the unit normal.
fn extrude_base(s: &Session, p: &Value) -> Option<(Vec3, Vec3)> {
    if let Some(fp) = p.get("face").or_else(|| p.get("faces").and_then(Value::as_array).and_then(|faces| faces.first())).and_then(vec3) {
        return Some((fp, super::face::face_normal_in(s, fp, str_(p, "face_body"))?));
    }
    let sid = feature_sketch(s, p, "Extrude").ok()?;
    let st = s.model.state();
    let ss = st.sketch(sid)?;
    if bool_(p, "thin").unwrap_or(false) {
        let outline = thin_outline(s, p, sid, "solid.extrude").ok()?;
        let thin = thin_param(s, p, sid, "solid.extrude", outline.as_ref()).ok()?;
        let q = thin_regions(s, ss, &thin, outline.as_ref().unwrap_or(&ProfileSel::All)).ok()?.first()?.interior_point();
        return Some((ss.plane.to_world(q), ss.plane.normal()));
    }
    let ps = &ss.profiles;
    let selection = sketch_profiles(s, p, sid, "Extrude").ok()?;
    let picked = matches!(selection, ProfileSel::Points { .. });
    // The profile a Profile Offset moves: the regions picked, joined where they touch.
    let drawn = || solidcraft_doc::select_profiles(ss, &selection).map(|regions| solidcraft_sketch::merge_regions(&regions)).unwrap_or_default();
    let q = match selection.clone() {
        ProfileSel::All => ps.first()?.region.interior_point(),
        ProfileSel::Indices { indices } => ps.get(*indices.first()?)?.region.interior_point(),
        ProfileSel::Points { points } => *points.first()?,
        selection @ (ProfileSel::Curves { .. }
        | ProfileSel::OffsetBoundaries { .. }
        | ProfileSel::TextRegions { .. }
        | ProfileSel::LinkedFaces { .. }
        | ProfileSel::DrawnMaterial
        | ProfileSel::DrawnMaterialFilled) => {
            let indices = solidcraft_doc::profile_selection_indices(ss, &selection).ok()?;
            ps.get(*indices.first()?)?.region.interior_point()
        }
        // Where the feature builds, also after a change of the regions (#22548, #35262).
        selection @ (ProfileSel::WholeBoundaries { .. } | ProfileSel::SidedCurves { .. } | ProfileSel::Mixed { .. }) => {
            let (indices, _) = solidcraft_doc::profile_selection_indices_lenient(ss, &selection).ok()?;
            ps.get(*indices.first()?)?.region.interior_point()
        }
    };
    Some((ss.plane.to_world(moved_profile_point(s, p, &drawn, q, picked)), ss.plane.normal()))
}

/// The point `q` inside one of the regions `drawn` gives, or, with a Profile Offset, a point inside
/// what the offset makes of that region (moved whole, as the feature moves it, so a side shared by
/// two picked profiles does not count): the same one where it was `picked` and is still inside, else the
/// one a profile drawn like that would give. An offset that cannot be built keeps `q`: the extrude
/// refuses it.
fn moved_profile_point(s: &Session, p: &Value, drawn: &dyn Fn() -> Vec<cad_values::Region2>, q: Vec2, picked: bool) -> Vec2 {
    let Some(offset) = expr(p, "profile_offset").and_then(|e| built_length(s, &e).ok()).filter(|d| solidcraft_sketch::moves_profile(*d)) else {
        return q;
    };
    let Some(region) = drawn().into_iter().find(|region| region.contains(q)) else { return q };
    let Ok(moved) = solidcraft_sketch::offset_regions(std::slice::from_ref(&region), offset) else { return q };
    if picked && moved.regions.iter().any(|r| r.contains(q)) {
        return q;
    }
    moved.regions.first().map_or(q, |r| r.interior_point())
}

/// How far an extrude with these parameters goes from its profile along the profile's normal
/// (negative: the other way). To an object, the target's height, on whichever side it is: the
/// extrude goes there and its `direction` does not count (#1633). Otherwise its distance, turned
/// round for the negative direction.
pub fn extrude_reach(s: &Session, p: &Value) -> Option<f64> {
    if let Some(to) = p.get("to") {
        let (base, n) = extrude_base(s, p)?;
        let h = match object_target(s, to, base, n, s.active_component)? {
            ObjectTarget::Point(t) => (t - base).dot(n),
            ObjectTarget::Level(h) => h,
        };
        return Some(h).filter(|h| h.is_finite());
    }
    let d = built_length(s, &expr(p, "distance")?).ok()?;
    let dir = str_(p, "direction").map(str::to_ascii_lowercase);
    Some(if matches!(dir.as_deref(), Some("negative" | "reverse" | "flip")) { -d } else { d })
}

/// How far past the profile [`auto_operation`] looks for material it starts in.
const START_PROBE_MM: f64 = 0.1;

/// What `operation: "auto"` means for an extrude with these parameters: `cut` when it goes
/// into a body, otherwise `join` when the active component has a solid. Keeping an
/// addition separate requires an explicit `new` operation.
///
/// "Goes into a body" is decided where the extrude starts: just past the profile in the
/// direction it grows, or halfway along it. With the halfway point alone, a cut dragged far
/// past a body's far side read as a Join (#1257).
/// An extrude To Object that comes to the picked face from the open is asked halfway to that face
/// (`reach_from_the_open`), not halfway to the pick (#45707).
///
/// Faces picked in the world are probed in the placed model; one that cannot be placed is the
/// error.
pub fn auto_operation(s: &Session, p: &Value) -> Result<Option<&'static str>> {
    let (st, frame) = if grouped_face(p).is_some() { (s.world_state()?, 0) } else { (s.model.state(), s.active_component) };
    Ok(auto_operation_in(s, p, &st, frame))
}

impl Session {
    /// Whether a cut or intersect that names no bodies takes part in every body of `st`: the
    /// active component has no body of its own while the model has some (a sketch in the
    /// assembly's root cutting through its parts, #1234), or only mesh bodies, which no cut can
    /// change, while another component has a solid (an imported mesh is a component of its own,
    /// #33717). The command and its preview both ask this, so the preview never refuses a cut the
    /// command makes (#3085).
    pub fn cut_takes_every_body(&self, st: &solidcraft_doc::ModelState) -> bool {
        let mut own = st.bodies.iter().filter(|b| !b.envelope && self.doc.model_body_component(b) == self.active_component).peekable();
        if own.peek().is_none() {
            return !st.bodies.is_empty();
        }
        own.all(|b| b.body.is_mesh()) && st.bodies.iter().any(|b| !b.envelope && !b.body.is_mesh() && b.is_closed())
    }
}

/// The first of an extrude's grouped face picks.
fn grouped_face(p: &Value) -> Option<Vec3> {
    p.get("faces").and_then(Value::as_array).and_then(|faces| faces.first()).and_then(vec3)
}

/// [`auto_operation`] probing the model `st`, which is in the frame of the component `frame`
/// (the root's for the placed model): a construction plane To / From Object is read there.
fn auto_operation_in(s: &Session, p: &Value, st: &solidcraft_doc::ModelState, frame: u64) -> Option<&'static str> {
    let symmetric = p.get("to").is_none() && str_(p, "direction").is_some_and(|d| d.eq_ignore_ascii_case("symmetric"));
    // Imported face groups can belong to a child of an empty active component.
    // Probe in the same coordinate frame as the face picks.
    let grouped = grouped_face(p);
    // The body the extrude starts on, when it is in a component inside the active one: it takes
    // part as the active component's own bodies do (#5679).
    let mut started_on = None;
    let mut hidden_face = None;
    let (base, n) = if let Some(point) = grouped {
        let hit = super::face::face_at_state(st, point, str_(p, "face_body")).ok().flatten()?;
        if !hit.near() {
            return None;
        }
        let normal = st.body(&hit.body)?.body.planar_face(hit.face as usize)?.normal();
        started_on = Some(hit.body);
        (point, normal)
    } else {
        if p.get("face").is_none()
            && let Ok(sketch) = feature_sketch(s, p, "Extrude")
        {
            hidden_face = hidden_face_body(s, sketch);
            started_on = face_body_reached(s, sketch).ok().flatten().filter(|_| hidden_face.is_none());
        }
        extrude_base(s, p)?
    };
    // The extrude starts at its From Object or start offset, not at the profile: probe from
    // there (#467). To an object it then reaches only from that start.
    let start = match p.get("from").and_then(|from| object_target(s, from, base, n, frame)) {
        Some(ObjectTarget::Point(from)) if grouped.is_none() => (from - base).dot(n),
        Some(ObjectTarget::Level(h)) if grouped.is_none() => h,
        _ => expr(p, "start_offset").and_then(|e| built_length(s, &e).ok()).unwrap_or(0.0),
    };
    let start = if start.is_finite() { start } else { 0.0 };
    let base = base + n * start;
    let d = if grouped.is_some() && p.get("to").is_some() {
        match object_target(s, p.get("to")?, base, n, frame)? {
            ObjectTarget::Point(t) => (t - base).dot(n),
            ObjectTarget::Level(h) => h,
        }
    } else if let Some(d) = extrude_reach(s, p) {
        if p.get("to").is_some() { d - start } else { d }
    } else {
        through_all_reach(st, p, base)?
    };
    if st.bodies.is_empty() || !d.is_finite() {
        return Some("new");
    }
    // Match the evaluator's implicit participants: a grouped cut from a component with
    // no body to cut considers every body; otherwise keep the active scope.
    // Explicit participants override either default.
    // A component with no body of its own works on those of the components inside it (#3223).
    // The participants only pick the scope here; the feature itself refuses a list of the
    // wrong type (`add_feature`), so a wrong type cannot make this cut anything. This preview
    // cannot fail, so it reads the list leniently.
    let mut parts = string_list_or_default(p, "participants");
    // "*" is what a cut that takes every body saves, which Edit Feature gives back (#1234): it is
    // no body's name, and `auto` reads it as the command did when it made the cut.
    if parts == ["*"] {
        parts.clear();
    }
    let implicit_all = grouped.is_some() && s.cut_takes_every_body(st);
    // A part scope (`*component:<id>`, T-6296), which an edited cut gives back, is every body of
    // that part, as the evaluator reads it.
    let part_scope = match parts.as_slice() {
        [one] => one.strip_prefix(solidcraft_doc::PART_SCOPE).and_then(|c| c.parse::<u64>().ok()),
        _ => None,
    };
    let mut bodies: Vec<_> = if let Some(component) = part_scope {
        st.bodies.iter().filter(|b| !b.envelope && b.component == component).collect()
    } else if !parts.is_empty() {
        // The Extrude window names every shown body: thousands on a large design.
        let parts: std::collections::HashSet<&str> = parts.iter().map(String::as_str).collect();
        st.bodies.iter().filter(|b| parts.contains(b.name.as_str())).collect()
    } else if implicit_all {
        // As the evaluator's `*`: every body but the envelopes, which only stand in for checks.
        st.bodies.iter().filter(|b| !b.envelope).collect()
    } else {
        active_scope(s, st)
    };
    // The hidden body the sketch is on is never probed: a Join or Cut that names no body leaves it alone.
    if parts.is_empty() && hidden_face.is_some() {
        bodies.retain(|b| shown_solid(s, b));
    }
    if parts.is_empty()
        && let Some(body) = started_on.as_deref().and_then(|name| st.body(name))
        && !bodies.iter().any(|b| b.name == body.name)
        && s.doc.component_within(s.doc.model_body_component(body), s.active_component)
    {
        bodies.push(body);
    }
    if bodies.is_empty() {
        return Some("new");
    }
    // A profile's points are in the active component's frame; a body placed differently (in a
    // moved or turned component) is probed where it is shown. Face picks are in `st`'s frame.
    let frames: Vec<Option<solidcraft_doc::Mat>> = bodies.iter().map(|b| if grouped.is_some() { None } else { into_body_frame(s, b) }).collect();
    // A point is inside a body only within its exact box: the others are not asked. On a design
    // of thousands of bodies every update of an extrude's distance classified the probes against
    // each of them, about a second an update.
    let boxes: Vec<Option<solidcraft_geom::Aabb3>> = bodies.iter().map(|b| inside_box(&b.body)).collect();
    let inside = |q: Vec3| {
        bodies.iter().zip(&frames).zip(&boxes).any(|((b, m), bx)| {
            let pt = m.as_ref().map_or(q, |m| solidcraft_doc::apply_point(m, q));
            if bx.as_ref().is_some_and(|bx| !bx.contains(pt)) {
                return false;
            }
            #[cfg(test)]
            AUTO_OPERATION_POINT_TESTS.with(|n| n.set(n.get() + 1));
            matches!(b.body.classify_point(pt), Ok(solidcraft_kernel::PointClass::Inside))
        })
    };
    // A step into whatever is right in front of the profile, short of the far end.
    let near = |d: f64| d.signum() * (d.abs() * 0.5).min(START_PROBE_MM);
    let into = |d: f64| inside(base + n * near(d)) || inside(base + n * (d * 0.5));
    if symmetric {
        let symmetric_offset = bool_(p, "symmetric_offset").unwrap_or(false) && start.abs() > 1e-9;
        if symmetric_offset {
            let pts = solidcraft_kernel::symmetric_offset_probe_points(base, n, start, d, START_PROBE_MM);
            return Some(if pts.into_iter().any(inside) { "cut" } else { "join" });
        }
        return Some(if into(d.abs()) || into(-d.abs()) { "cut" } else { "join" });
    }
    // Whether the way from the profile to `reach` along `travel` meets none of the bodies: one it
    // goes through first is cut.
    let nothing_before = |travel: Vec3, reach: f64| {
        bodies.iter().zip(&frames).all(|(b, m)| {
            let into = |m: &solidcraft_doc::Mat| (solidcraft_doc::apply_point(m, base), solidcraft_doc::apply_vector(m, travel));
            let (from, along) = m.as_ref().map_or((base, travel), into);
            let mut way = solidcraft_geom::Aabb3::EMPTY;
            way.add(from);
            way.add(from + along * reach);
            // (a mesh body answers no ray: its box stands for it)
            let tol = b.body.tolerance();
            b.body.exact_bounds().is_ok_and(|bx| !bx.may_penetrate(&way, tol))
                || b.body.face_hits_by_ray(from.into(), along.into()).is_ok_and(|hits| !meets_before(&hits, reach, tol))
        })
    };
    // Halfway to a To pick can lie inside a body the extrude only comes up to: it is then asked
    // halfway to where it meets the picked face.
    let half = base + n * (d * 0.5);
    let d = match p.get("to").and_then(vec3) {
        Some(to) if !inside(base + n * near(d)) && inside(half) => {
            let frame = grouped.is_none().then_some(frame);
            let travel = n * d.signum();
            let reach = reach_from_the_open(s, st, frame, (base, half), travel, to).filter(|&reach| nothing_before(travel, reach));
            reach.map_or(d, |reach| reach * d.signum())
        }
        _ => d,
    };
    // To Next ends at the first face in its way: only what lies right in front of the profile
    // tells a cut from an addition.
    if to_next_given(p) {
        return Some(if inside(base + n * near(d)) { "cut" } else { "join" });
    }
    if into(d) {
        Some("cut")
    } else {
        // A profile can meet material along its side, or only around part of a
        // screw boss. A single point behind its centre cannot establish contact.
        // Default additions to Join and let the boolean merge the actual geometry.
        Some("join")
    }
}

/// The box outside which [`solidcraft_kernel::Body::classify_point`] never finds `body`'s
/// material: its exact box grown by twice its record's tolerance, as [`solidcraft_kernel::apart`]
/// takes it. `None` (classify every point) for a mesh body, whose box is its triangles' and
/// whose parity test can count a point outside an open mesh as inside, for a body another
/// kernel holds, and when the box cannot be measured.
fn inside_box(body: &solidcraft_kernel::Body) -> Option<solidcraft_geom::Aabb3> {
    if body.is_mesh() || body.held_body().is_some() {
        return None;
    }
    let bx = body.exact_bounds().ok()?.inflated(2.0 * body.tolerance());
    // A box with a coordinate that is not a number would hold no point: classify every one instead.
    [bx.min.x, bx.min.y, bx.min.z, bx.max.x, bx.max.y, bx.max.z].iter().all(|c| !c.is_nan()).then_some(bx)
}

#[cfg(test)]
thread_local! {
    static AUTO_OPERATION_POINT_TESTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many points [`auto_operation`] classified against a body on this thread (tests).
#[cfg(test)]
pub(crate) fn auto_operation_point_tests() -> usize {
    AUTO_OPERATION_POINT_TESTS.with(std::cell::Cell::get)
}

/// Whether a ray's `hits` hold one between its start and `reach`, off both by more than `tol`.
fn meets_before(hits: &[solidcraft_kernel::api::FaceHit], reach: f64, tol: f64) -> bool {
    hits.iter().any(|h| h.distance > tol && reach - h.distance > tol)
}

/// How far an extrude To Object goes from its start `base` along `travel` before it first meets
/// the face picked at `to`, when it comes to that face from the open. A pick on a round or
/// slanted face says nothing of that by its own height: one on the upper half of a lying shaft is
/// higher than the shaft's middle, so for a profile under the shaft halfway to it lies inside the
/// shaft, and a post up to the shaft read as a Cut (#45707).
///
/// `None` when the pick's height stands: on no face, on a mesh body, on an edge whose level is the
/// end, on a face the line from `base` misses, or on one it meets after other faces of the body (a
/// bore's wall, a part's far side), where the extrude goes through the body to get there. Also
/// when `half`, the point halfway to the pick, is not in the picked body: another one is there.
///
/// `st` is seen from the component `frame`, as the evaluator finds the face; `None` for the
/// placed model, where grouped faces are picked.
fn reach_from_the_open(
    s: &Session,
    st: &solidcraft_doc::ModelState,
    frame: Option<u64>,
    (base, half): (Vec3, Vec3),
    travel: Vec3,
    to: Vec3,
) -> Option<f64> {
    let seen = match frame {
        Some(component) => solidcraft_doc::state_in_frame(&s.doc, st, component).ok()?,
        None => std::borrow::Cow::Borrowed(st),
    };
    let hit = super::face::face_at_state(&seen, to, None).ok().flatten().filter(super::face::FaceHit::near)?;
    let body = &seen.body(&hit.body)?.body;
    if body.is_mesh() || !matches!(body.classify_point(half), Ok(solidcraft_kernel::PointClass::Inside)) {
        return None;
    }
    let plane = cad_values::Plane::from_normal(base, travel)?;
    let on_edge = solidcraft_kernel::comb_edge_near(body, to).ok()?.is_some_and(|(off, _)| off <= hit.tolerance());
    if on_edge && solidcraft_doc::to_end_is_flat(&seen, &plane, to) {
        return None;
    }
    // A round side can be several faces of one surface, as on many imported shafts: the half that
    // faces the profile is met first, whichever half was picked.
    let picked = hit.face as usize;
    let surface = solidcraft_kernel::face_surface(body, picked);
    let region = body.exact_bounds().ok()?;
    let is_picked = |face: usize| {
        let same = |a, b| solidcraft_kernel::same_surface(a, &b, body.tolerance(), &region);
        face == picked || surface.as_ref().zip(solidcraft_kernel::face_surface(body, face)).is_some_and(|(a, b)| same(a, b))
    };
    let hits = body.face_hits_by_ray(base.into(), travel.into()).ok()?;
    let reach = hits.iter().find(|h| h.distance > body.tolerance() && is_picked(h.face))?.distance;
    let before = base + travel * (reach * 0.5);
    let open = !meets_before(&hits, reach, body.tolerance()) && matches!(body.classify_point(before), Ok(solidcraft_kernel::PointClass::Outside));
    open.then_some(reach)
}

/// How far a Through All extrude with no distance reaches from `base`, signed by its
/// direction: past every body of the model. Without it `auto` could not tell a cut through
/// a part from an addition and made a separate body.
fn through_all_reach(st: &solidcraft_doc::ModelState, p: &Value, base: Vec3) -> Option<f64> {
    let through_all = bool_(p, "through_all").unwrap_or(false) || str_(p, "extent").is_some_and(|e| e.eq_ignore_ascii_case("through_all"));
    if !through_all && !to_next_given(p) {
        return None;
    }
    let reach = st
        .bodies
        .iter()
        .filter_map(|b| b.body.exact_bounds().ok())
        .filter(|bb| !bb.is_empty())
        .map(|bb| bb.center().dist(base) + bb.diagonal())
        .filter(|r| r.is_finite())
        .fold(1.0, f64::max);
    let dir = str_(p, "direction").map(str::to_ascii_lowercase);
    Some(if matches!(dir.as_deref(), Some("negative" | "reverse" | "flip")) { -reach } else { reach })
}

/// Whether a solid extrude's parameters ask for To Next: `to_next: true` or `extent: to_next`.
fn to_next_given(p: &Value) -> bool {
    bool_(p, "to_next").unwrap_or(false) || str_(p, "extent").is_some_and(|e| e.eq_ignore_ascii_case("to_next"))
}

/// A solid extrude's To Next ([`solidcraft_doc::Extent::to_next`]), refused with an extent
/// choice it does not go with.
fn to_next_param(p: &Value, cmd: &str) -> Result<bool> {
    if p.get("to_next").is_some_and(|v| !v.is_boolean()) {
        return Err(bad(cmd, "`to_next` must be true or false"));
    }
    if !to_next_given(p) {
        return Ok(false);
    }
    let symmetric = str_(p, "direction").is_some_and(|d| d.eq_ignore_ascii_case("symmetric"));
    let thin = bool_(p, "thin").unwrap_or(false);
    let through_all = bool_(p, "through_all").unwrap_or(false) || str_(p, "extent").is_some_and(|e| e.eq_ignore_ascii_case("through_all"));
    let conflict = ["to", "to_offset", "distance2", "through_all2", "to2", "taper", "taper2", "extend_to_face", "symmetric_offset"]
        .into_iter()
        .find(|key| p.get(*key).is_some_and(|v| !v.is_null() && v != &Value::Bool(false)))
        .map(|key| format!("`{key}`"))
        .or_else(|| through_all.then(|| "`through_all`".to_string()))
        .or_else(|| symmetric.then(|| "`direction: symmetric`".to_string()))
        .or_else(|| thin.then(|| "`thin`".to_string()));
    match conflict {
        Some(key) => Err(bad(cmd, format!("{key} does not go with `to_next`: each part of the profile runs on until it meets a body"))),
        None => Ok(true),
    }
}

pub(super) fn operation(p: &Value, cmd: &str) -> Result<Operation> {
    match str_(p, "operation") {
        None => Ok(Operation::NewBody),
        Some(o) => Operation::parse(o).ok_or_else(|| bad(cmd, format!("unknown operation `{o}` (new, join, cut, intersect)"))),
    }
}

/// The sketch a feature uses: `sketch` param, the active sketch, or the last sketch.
pub(crate) fn feature_sketch(s: &Session, p: &Value, cmd: &str) -> Result<u64> {
    if let Some(v) = p.get("sketch") {
        let key = sketch_key(Some(v)).ok_or_else(|| bad(cmd, "`sketch` must be an id or name"))?;
        let f = sketch_or_feature(s, &key, cmd)?.ok_or_else(|| bad(cmd, format!("no sketch `{key}`")))?;
        return match f.kind {
            FeatureKind::Sketch { .. } => Ok(f.id),
            _ => Err(bad(cmd, format!("`{key}` is not a sketch"))),
        };
    }
    if let Some(a) = super::sketch_store::active(s) {
        return Ok(a);
    }
    if let Some(id) = s.edit_source_sketch {
        return s
            .doc
            .feature(id)
            .filter(|feature| matches!(feature.kind, FeatureKind::Sketch { .. }))
            .map(|_| id)
            .ok_or_else(|| bad(cmd, "the finished sketch has no geometry to use"));
    }
    let limit = s.doc.marker.unwrap_or(usize::MAX);
    s.doc
        .features
        .iter()
        .take(limit)
        .rev()
        .find(|f| matches!(f.kind, FeatureKind::Sketch { .. }))
        .map(|f| f.id)
        .ok_or_else(|| bad(cmd, "there is no sketch to use (create one first)"))
}

/// Profiles picked by index or point are stored by the curve ids of each profile's outer loop
/// as the sketch is now solved, so they follow the geometry when parameters move it. A pick
/// whose curves would not find that same profile again (two profiles bounded by the same
/// curves) is stored by the side of each of those curves it lies on, when that tells it from the
/// others, and otherwise stays as given: by its points, or by its indices. Curve picks are checked: one that names no profile, or several, is
/// refused now rather than failing later.
///
/// `exact` keeps each index or point pick to the region it names. Otherwise a pick on a drawn
/// profile that reference geometry cuts into regions takes the whole drawn profile
/// ([`drawn_profile_regions`], #5302).
pub(super) fn stable_profiles(s: &Session, kind: &mut FeatureKind, exact: bool) -> Result<()> {
    let st = s.model.state();
    for (sketch, sel) in kind.profile_sels_mut() {
        let Some(ss) = st.sketch(sketch) else { continue };
        stable_one(s, sketch, ss, sel, exact)?;
        // Once the whole pick is known: an outline that is picked too is not beside it (#41528).
        solidcraft_doc::keep_outlines_beside(ss, sel);
    }
    Ok(())
}

/// A patch's 3D loops, given by index, are kept by their curves too, so they stay the same loops
/// when others are deleted (#36913).
pub(super) fn stable_patch_loops(s: &Session, kind: &mut FeatureKind) {
    if let FeatureKind::Patch { sketch: Some(sketch), profiles_3d, loops_3d, .. } = kind {
        *loops_3d = s.model.state().sketch(sketch.0).map(|ss| solidcraft_doc::capture_patch_loops(ss, profiles_3d)).unwrap_or_default();
    }
}

/// [`stable_profiles`] for one selection of one sketch. A mixed list keeps each entry as that
/// entry's own form is kept when it is alone in a list: an index or a point by the curves around
/// its region (and their sides, for twins), a point the sides can't name by the point, a curve pick
/// by its curves.
fn stable_one(s: &Session, sketch: u64, ss: &solidcraft_doc::SolvedSketch, sel: &mut ProfileSel, exact: bool) -> Result<()> {
    use solidcraft_doc::sketch::profile_at_point;
    if matches!(sel, ProfileSel::Mixed { .. }) {
        // Checked by the resolver evaluation uses before any pick is captured: a bounded,
        // non-empty list, no list inside another, each pick naming its region.
        solidcraft_doc::profile_selection_indices(ss, sel)?;
    }
    if let ProfileSel::Mixed { picks } = sel {
        for pick in picks.iter_mut() {
            if matches!(pick, ProfileSel::Mixed { .. }) {
                return Err(EngineError::Other("a mixed profile list cannot hold another".into()));
            }
            stable_one(s, sketch, ss, pick, exact)?;
        }
        return Ok(());
    }
    // An empty selection (a patch asked for only the sketch's 3D loops, #741) has nothing to
    // capture: it stays empty.
    if matches!(sel, ProfileSel::Indices { indices } if indices.is_empty()) {
        return Ok(());
    }
    let mut given_points = None;
    let indices = match sel {
        ProfileSel::Indices { indices } => {
            let have = ss.profiles.len();
            if indices.len() > have {
                return Err(EngineError::Other(format!("{} profiles are listed, but {} has {have}", indices.len(), ss.name)));
            }
            if let Some(i) = indices.iter().find(|i| **i >= have) {
                return Err(EngineError::Other(format!("there is no profile {i} in {} (it has {have})", ss.name)));
            }
            solidcraft_doc::profile_selection_indices(ss, sel)?
        }
        ProfileSel::Points { points } => {
            if points.len() > ss.profiles.len() {
                return Err(EngineError::Other(format!(
                    "{} profile points are given, but {} has {} profiles",
                    points.len(),
                    ss.name,
                    ss.profiles.len()
                )));
            }
            let Some(indices) = points.iter().map(|point| profile_at_point(&ss.profiles, *point)).collect::<Option<Vec<_>>>() else { return Ok(()) };
            let mut seen = std::collections::BTreeSet::new();
            if let Some(i) = indices.iter().find(|i| !seen.insert(**i)) {
                return Err(EngineError::Other(format!("two profile points pick the same profile ({i}) in {}", ss.name)));
            }
            given_points = Some(points.clone());
            indices
        }
        ProfileSel::Curves { loops, .. } => {
            // The command's ordinary curve lists are sets, including repeated
            // caller IDs. Saved graph-span multisets retain their legacy meaning.
            // Reserved offset roles never use this ordinary normalization.
            let mut normalized = loops.clone();
            let mut dynamic_loops = Vec::with_capacity(normalized.len());
            let reserved = ss
                .sketch
                .offsets
                .iter()
                .filter_map(|offset| offset.topology.as_ref())
                .flat_map(|topology| topology.roles.iter().map(|role| role.output.as_str()))
                .collect::<std::collections::BTreeSet<_>>();
            for curves in &mut normalized {
                let dynamic = curves.iter().any(|curve| reserved.contains(curve.as_str()));
                dynamic_loops.push(dynamic);
                if !dynamic {
                    let mut seen = std::collections::BTreeSet::new();
                    curves.retain(|curve| seen.insert(curve.clone()));
                }
            }
            let count = normalized.len();
            let mut selection = ProfileSel::Curves { loops: normalized, sides: Vec::new(), holes: Vec::new(), beside: Vec::new() };
            let found = solidcraft_doc::profile_selection_indices(ss, &selection)?;
            // The side of each curve the named profiles lie on, so the pick still names them
            // when a change makes a twin bounded by the same curves (#23291). Offset roles are
            // renamed by their offset, so loops with them keep their curves alone.
            if found.len() == count
                && let ProfileSel::Curves { loops, sides, holes, .. } = &mut selection
            {
                *sides = solidcraft_doc::picked_sides(ss, &found, loops, &dynamic_loops);
                *holes = solidcraft_doc::picked_holes(ss, &found);
            }
            *sel = selection;
            return Ok(());
        }
        ProfileSel::OffsetBoundaries { .. }
        | ProfileSel::WholeBoundaries { .. }
        | ProfileSel::TextRegions { .. }
        | ProfileSel::LinkedFaces { .. }
        | ProfileSel::SidedCurves { .. }
        | ProfileSel::DrawnMaterial
        | ProfileSel::DrawnMaterialFilled => {
            // Explicit identities retain the caller's semantics. Validate through the
            // same resolver as recomputation, including reserved-role precedence.
            solidcraft_doc::profile_selection_indices(ss, sel)?;
            return Ok(());
        }
        ProfileSel::All | ProfileSel::Mixed { .. } => return Ok(()),
    };
    let picked = if exact { indices.clone() } else { drawn_profile_regions(ss, &indices) };
    let captured = solidcraft_doc::capture_profile_selection(ss, &picked)?;
    // Twins (regions the curves around them can't tell apart, such as the halves of a lens a
    // line cuts) are captured by the sides of those curves they lie on (#22548), or else by
    // their numbers, which name other regions or none once a parameter changes the sketch's
    // regions. A pick by points whose twins the sides can't tell apart keeps its points instead:
    // each finds the region it lies in (#22390). One the sides name is saved by them, as an index
    // pick is: a saved point stays where it was while the curves move, so a parameter that moves
    // a curve past it would silently take the region now under it (#35324).
    let captured = match (captured, given_points) {
        (ProfileSel::Indices { .. }, Some(points)) if picked == indices => ProfileSel::Points { points },
        (captured, _) => captured,
    };
    *sel = match captured {
        ProfileSel::OffsetBoundaries { associations }
            if associations.iter().any(|id| {
                s.doc
                    .sketch(sketch)
                    .is_ok_and(|raw| !raw.offsets.iter().filter_map(|offset| offset.topology.as_ref()).any(|topology| topology.id == *id))
            }) =>
        {
            // Legacy upgrade descriptors belong to the solved copy. Persist the
            // complete original role IDs instead of an unsaved association ID.
            let loops = associations
                .iter()
                .map(|id| {
                    ss.sketch
                        .offsets
                        .iter()
                        .filter_map(|offset| offset.topology.as_ref())
                        .find(|topology| topology.id == *id)
                        .map(|topology| topology.roles.iter().map(|role| role.output.clone()).collect())
                        .ok_or_else(|| EngineError::Other(format!("offset association `{id}` changed during profile capture")))
                })
                .collect::<Result<Vec<_>>>()?;
            ProfileSel::Curves { loops, sides: Vec::new(), holes: Vec::new(), beside: Vec::new() }
        }
        captured => captured,
    };
    Ok(())
}

/// The regions a picked profile stands for.
///
/// A drawn profile cut by reference geometry that crosses it (the projected outline of the face
/// a sketch is on) is several regions of the sketch's graph, and picking one of them takes the
/// whole drawn profile (#5302): the regions that share a drawn curve with the picked one are
/// the parts of that outline, split by the reference geometry crossing it. Reference geometry
/// that stays inside the drawn profile (the rim of a counterbored hole) bounds an inner region
/// of it, a real boundary of the material, so the pick keeps its own region. The drawn profiles
/// are the disjoint faces of the drawn graph, so a drawn hole keeps filling only itself
/// (#5176).
fn drawn_profile_regions(ss: &solidcraft_doc::SolvedSketch, indices: &[usize]) -> Vec<usize> {
    const MAX_PROFILES: usize = 10_000;
    if indices.is_empty() || indices.len() > MAX_PROFILES || ss.profiles.len() > MAX_PROFILES {
        return indices.to_vec();
    }
    let drawn = solidcraft_sketch::find_drawn_profiles(&ss.sketch);
    if drawn.is_empty() || drawn.len() >= ss.profiles.len() {
        return indices.to_vec();
    }
    // The curves the user drew: the drawn profiles are made of them, the reference geometry is
    // not part of them.
    let drawn_curves: std::collections::BTreeSet<&str> = ss
        .sketch
        .curves
        .iter()
        .enumerate()
        .filter(|(index, curve)| {
            !curve.construction && !curve.centerline && !curve.infinite && (!ss.sketch.is_linked_curve(*index) || ss.sketch.is_text_curve(*index))
        })
        .map(|(_, curve)| curve.id.as_str())
        .collect();
    let mut out: Vec<usize> = Vec::with_capacity(indices.len());
    for index in indices {
        let Some(picked) = ss.profiles.get(*index) else { continue };
        // The drawn profile the picked region belongs to: the region around it that the drawn
        // geometry alone bounds.
        let probe = picked.region.interior_point();
        let Some(owner) = drawn.iter().find(|profile| profile.region.contains(probe)) else {
            out.push(*index);
            continue;
        };
        // The drawn curves the picked region is bounded by.
        let picked_curves: std::collections::BTreeSet<&str> = picked
            .outer_curves
            .iter()
            .chain(picked.hole_curves.iter().flatten())
            .map(String::as_str)
            .filter(|id| drawn_curves.contains(id))
            .collect();
        if picked_curves.is_empty() {
            out.push(*index);
            continue;
        }
        // The regions of the drawn profile that share a drawn curve with the picked one: the
        // parts of the same outline, cut apart by reference geometry crossing it.
        let pieces: Vec<usize> = ss
            .profiles
            .iter()
            .enumerate()
            .filter(|(_, profile)| owner.region.contains(profile.region.interior_point()))
            .filter(|(_, profile)| {
                profile.outer_curves.iter().chain(profile.hole_curves.iter().flatten()).any(|id| picked_curves.contains(id.as_str()))
            })
            .map(|(index, _)| index)
            .collect();
        if pieces.is_empty() {
            out.push(*index);
        } else {
            out.extend(pieces);
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// `exact_regions: true`: each index or point pick is the region it names, never grown to the
/// whole drawn profile. The dialogs send it: they highlight exactly the regions picked, and OK
/// must build those (#6724).
pub(super) fn exact_regions(p: &Value) -> bool {
    bool_(p, "exact_regions").unwrap_or(false)
}

/// A feature holds the default pick ([`ProfileSel::is_drawn_material`], #33362) only where it is
/// the default, saved when `profiles` is left out ([`default_extrude_profiles`]): a solid extrude,
/// a revolve, a sweep, a loft's sections, a cell grid, a living hinge or a base flange. Their
/// editors keep it while the picks are unchanged; another feature's editor (a patch, a frame
/// member) would save the profiles it has. A thin extrude names its wall's sides by the
/// outline's curves as they are when it is made, so it cannot follow an outline drawn again.
/// Checked where a feature is made or redefined and on Timeline Edit.
pub(super) fn check_drawn_material(kind: &FeatureKind, cmd: &str) -> Result<()> {
    // Every one the feature holds, wherever it is: as a pick of a mixed list, or in a selection the
    // geometry walker leaves out (a thin extrude's, a perforation's without a sketch).
    let saved = serde_json::to_value(kind).map_err(|e| EngineError::Other(e.to_string()))?;
    let anywhere = drawn_material_count(&saved);
    if anywhere == 0 {
        return Ok(());
    }
    if matches!(kind, FeatureKind::Extrude { thin: Some(_), .. }) {
        return Err(bad(cmd, r#"a thin extrude takes picked `profiles`, not `{"type": "drawn_material"}` (the default of a solid one)"#));
    }
    let eligible = matches!(
        kind,
        FeatureKind::Extrude { .. }
            | FeatureKind::Revolve { .. }
            | FeatureKind::Sweep { .. }
            | FeatureKind::Loft { .. }
            | FeatureKind::CellGrid { .. }
            | FeatureKind::LivingHinge { .. }
            | FeatureKind::SheetBase { .. }
    );
    // Each must be a whole selection of the feature's own, as the walker finds them.
    let whole = kind.profile_sels().iter().filter(|(_, sel)| sel.is_drawn_material()).count();
    if !eligible || whole != anywhere {
        return Err(bad(
            cmd,
            r#"`{"type": "drawn_material"}` is the default of a solid feature's profiles, a whole selection of its own; pick the profiles"#,
        ));
    }
    Ok(())
}

/// How many default picks (with or without the mark) a saved feature holds, at any depth.
fn drawn_material_count(v: &Value) -> usize {
    let mut count = 0;
    let mut stack = vec![v];
    while let Some(v) = stack.pop() {
        match v {
            Value::Object(fields) => {
                if matches!(fields.get("type").and_then(Value::as_str), Some("drawn_material" | "drawn_material_filled")) {
                    count += 1;
                }
                stack.extend(fields.values());
            }
            Value::Array(items) => stack.extend(items.iter()),
            _ => {}
        }
    }
    count
}

pub(crate) fn profiles(p: &Value, cmd: &str) -> Result<ProfileSel> {
    let Some(v) = p.get("profiles") else { return Ok(ProfileSel::All) };
    match v {
        Value::Object(fields) => {
            if fields.get("type").and_then(Value::as_str) == Some("whole_boundaries") {
                return solidcraft_doc::whole_profile_selection_from_value(v).map_err(|error| bad(cmd, error.to_string()));
            }
            if fields.get("type").and_then(Value::as_str) == Some("text_regions") {
                return solidcraft_doc::text_regions_selection_from_value(v).map_err(|error| bad(cmd, error.to_string()));
            }
            if fields.get("type").and_then(Value::as_str) == Some("linked_faces") {
                return solidcraft_doc::linked_faces_selection_from_value(v).map_err(|error| bad(cmd, error.to_string()));
            }
            if fields.get("type").and_then(Value::as_str) == Some("sided_curves") {
                return solidcraft_doc::sided_curves_selection_from_value(v).map_err(|error| bad(cmd, error.to_string()));
            }
            // The saved form of "what an extrude takes when `profiles` is left out" (#33362), as
            // Timeline Edit sends a stored selection back.
            // It is kept as sent: an edit that leaves the profiles alone adds no mark.
            if let Some(tag @ ("drawn_material" | "drawn_material_filled")) = fields.get("type").and_then(Value::as_str) {
                if fields.len() != 1 {
                    return Err(bad(cmd, format!(r#"`{{"type": "{tag}"}}` takes no other fields"#)));
                }
                // Which features may hold it is checked on the feature ([`check_drawn_material`]).
                return Ok(if tag == "drawn_material" { ProfileSel::DrawnMaterial } else { ProfileSel::DrawnMaterialFilled });
            }
            if !fields.contains_key("offset_boundaries") && fields.get("type").and_then(Value::as_str) != Some("offset_boundaries") {
                return Err(bad(
                    cmd,
                    r#"`profiles` must be `"all"`, an index such as `0`, indices such as `[0]`, point picks such as `[{"point": [0, 0]}]` or curve-id picks such as `[{"curves": ["c1"]}]`"#,
                ));
            }
            let associations = fields
                .get("offset_boundaries")
                .or_else(|| (fields.get("type").and_then(Value::as_str) == Some("offset_boundaries")).then(|| fields.get("associations")).flatten())
                .and_then(Value::as_array)
                .ok_or_else(|| bad(cmd, "profile object must provide `offset_boundaries: [association ids]`"))?;
            if associations.is_empty() || associations.len() > 128 {
                return Err(bad(cmd, "offset profile selection needs 1 to 128 association ids"));
            }
            let associations = associations
                .iter()
                .map(|id| {
                    id.as_str()
                        .filter(|id| !id.is_empty() && id.len() <= 512)
                        .map(str::to_string)
                        .ok_or_else(|| bad(cmd, "offset association ids must be nonempty strings of at most 512 bytes"))
                })
                .collect::<Result<Vec<_>>>()?;
            if associations.iter().collect::<std::collections::BTreeSet<_>>().len() != associations.len() {
                return Err(bad(cmd, "offset association ids must be unique"));
            }
            Ok(ProfileSel::OffsetBoundaries { associations })
        }
        Value::String(s) if s.eq_ignore_ascii_case("all") => Ok(ProfileSel::All),
        Value::Number(n) => Ok(ProfileSel::Indices { indices: vec![n.as_u64().ok_or_else(|| bad(cmd, "profile index"))? as usize] }),
        Value::Array(a) if a.is_empty() => Err(bad(cmd, "`profiles` is empty")),
        Value::Array(a) if a.len() > 10_000 => Err(bad(cmd, "too many profiles")),
        Value::Array(a) => {
            if a.iter().all(Value::is_u64) {
                // Each profile once: a repeat would build the same body again.
                let mut seen = std::collections::BTreeSet::new();
                let mut indices = Vec::with_capacity(a.len());
                for i in a.iter().filter_map(Value::as_u64) {
                    let i = usize::try_from(i).map_err(|_| bad(cmd, format!("there is no profile {i}")))?;
                    if !seen.insert(i) {
                        return Err(bad(cmd, format!("profile {i} is listed twice")));
                    }
                    indices.push(i);
                }
                return Ok(ProfileSel::Indices { indices });
            }
            if a.iter().all(|x| x.get("point").is_some()) {
                let pts =
                    a.iter().map(|x| x.get("point").and_then(vec2).ok_or_else(|| bad(cmd, "profile point must be [x, y]"))).collect::<Result<_>>()?;
                return Ok(ProfileSel::Points { points: pts });
            }
            // [[ids]], [{curves: [...]}] or recipe-style [{loops: [{outer: true, curves: [...]}]}].
            let mut loops = Vec::new();
            for x in a {
                loops.push(curve_entry_ids(cmd, x)?);
            }
            Ok(ProfileSel::Curves { loops, sides: Vec::new(), holes: Vec::new(), beside: Vec::new() })
        }
        _ => Err(bad(cmd, "`profiles` must be \"all\" or a list")),
    }
}

/// The length `e` comes to as the feature reads it when it is rebuilt: a bare number beside a
/// parameter is in the design's units (`1 - w` in an inch design is 1 in less `w`, #9015), where
/// [`solidcraft_doc::Document::eval`] reads it as mm. So does a bare number in a formula naming
/// none (`1 + 0` is 1 in and 0 in).
pub(super) fn built_length(s: &Session, e: &str) -> solidcraft_doc::Result<f64> {
    typed(e)?;
    // Only a formula reads differently; a plain number needs no parameter values.
    if solidcraft_doc::expr::is_literal(e) {
        s.doc.eval(e, Kind::Length)
    } else {
        solidcraft_doc::Document::eval_as_features(&s.doc.evaluation_values(), e, Kind::Length)
    }
}

/// Refuse a value given as a number with a thousands separator, which evaluating reads as a
/// product ([`solidcraft_doc::expr::thousands_separator`]). Only for a value being given: a saved
/// one is read as it was built.
pub(super) fn typed(e: &str) -> solidcraft_doc::Result<()> {
    if SAVED_VALUES.with_borrow(|saved| saved.iter().any(|saved| saved == e.trim())) {
        return Ok(());
    }
    solidcraft_doc::expr::thousands_separator(e).map_or(Ok(()), |why| Err(solidcraft_doc::DocError::Expr(why)))
}

/// The texts that give the saved value `saved` again: its own and, for one without a unit, what a
/// dialog sends for it in an inch design, `(1 100) * 1 in`, the size `1 100` is built with there. A
/// radius kept as half of a diameter, `(1 100) / 2`, is sent as that diameter.
fn restatements(doc: &solidcraft_doc::Document, saved: &str) -> Vec<String> {
    let unit = solidcraft_doc::expr::length_unit_or_mm(&doc.units);
    let saved = saved.trim();
    let mut texts = vec![saved.to_string(), format!("({saved}) * 1 {unit}")];
    let diameter = saved.strip_prefix('(').and_then(|rest| rest.strip_suffix(") / 2"));
    if let Some(diameter) = diameter.filter(|d| !d.contains(['(', ')'])) {
        texts.push(format!("(({diameter}) * 1 {unit}) / 2"));
    }
    texts
}

thread_local! {
    /// The texts that [`typed`] takes as saved values while a [`SavedValues`] lives.
    static SAVED_VALUES: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// While it lives, [`typed`] accepts the values an edited feature was saved with: an edit reads all
/// of its values again, and a dialog sends them all, also those nobody touched (#38118). Whoever
/// makes one checks the values the edit changes by itself, without it.
pub(super) struct SavedValues(Vec<String>);

impl SavedValues {
    pub(super) fn keep<'a>(doc: &solidcraft_doc::Document, values: impl IntoIterator<Item = &'a str>) -> Self {
        Self(SAVED_VALUES.replace(values.into_iter().flat_map(|value| restatements(doc, value)).collect()))
    }
}

impl Drop for SavedValues {
    fn drop(&mut self) {
        SAVED_VALUES.set(std::mem::take(&mut self.0));
    }
}

/// Refuses a value of `new` that isn't the one `old`, the same feature before the edit, has in its
/// place, if it is a number with a thousands separator (#37974).
pub(super) fn check_changed_values(doc: &solidcraft_doc::Document, old: &FeatureKind, new: &FeatureKind, cmd: &str) -> Result<()> {
    let saved = old.values();
    for (label, value) in new.values_changed_from(old) {
        if saved.iter().any(|(at, saved)| *at == label && restatements(doc, saved).iter().skip(1).any(|text| text == value.trim())) {
            continue;
        }
        typed(value).map_err(|why| bad(cmd, format!("{label}: {why}")))?;
    }
    Ok(())
}

/// [`solidcraft_doc::Document::eval`] of a value being given, not of a saved one ([`typed`]).
pub(super) fn typed_value(doc: &solidcraft_doc::Document, e: &str, kind: Kind) -> solidcraft_doc::Result<f64> {
    typed(e)?;
    doc.eval(e, kind)
}

/// Whether `e` can be read as a `kind`: a length as the feature reads it ([`built_length`]).
pub(super) fn check_expr(s: &Session, e: &str, kind: Kind, cmd: &str, what: &str) -> Result<()> {
    let read = if kind == Kind::Length { built_length(s, e) } else { typed_value(&s.doc, e, kind) };
    read.map(|_| ()).map_err(|err| bad(cmd, format!("{what}: {err}")))
}

/// A number or an expression under `key` that may be left out: `None` when absent, null or blank
/// (a dialog sends an empty field). A value given that is neither (a number past 1e9, `true`, a
/// list) is refused naming it, never read as left out, which would build the default instead.
pub(super) fn optional_expr(p: &Value, key: &str, cmd: &str) -> Result<Option<Expr>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(t)) if t.trim().is_empty() => Ok(None),
        given => expr(p, key).map(Some).ok_or_else(|| bad(cmd, format!("`{key}` {}", expr_problem(given)))),
    }
}

/// A pattern count: a whole, unit-less number (see `expr::eval_count`).
pub(super) fn check_count(s: &Session, e: &str, cmd: &str, what: &str) -> Result<()> {
    let (vals, _) = s.doc.param_values();
    typed(e).and_then(|()| solidcraft_doc::expr::eval_count(e, &vals)).map(|_| ()).map_err(|err| bad(cmd, format!("{what}: {err}")))
}

/// A pattern's spacing `what` of zero, with `count` asking for more than one copy, puts every copy
/// on the original (#9088): refused when given. A negative spacing runs the other way and is kept.
/// Checked here, where the command is given, so a design saved with such a pattern still builds
/// as it did.
fn refuse_zero_spacing(s: &Session, cmd: &str, count: &str, spacing: &str, what: &str) -> Result<()> {
    let vals = s.doc.evaluation_values();
    let copies = solidcraft_doc::expr::eval_count(count, &vals).unwrap_or(0.0);
    let step = solidcraft_doc::Document::eval_as_features(&vals, spacing, Kind::Length).unwrap_or(f64::NAN);
    if copies > 1.0 && step == 0.0 {
        return Err(bad(cmd, format!("`{what}` must not be zero: every copy would sit on the original (a negative {what} runs the other way)")));
    }
    Ok(())
}

/// A circular pattern whose `angle` puts every copy on the original, 0 or whole turns between
/// neighbours, is refused when given, as a zero spacing is ([`refuse_zero_spacing`]): a design
/// saved with one still builds as it did.
fn refuse_stacking_angle(s: &Session, cmd: &str, count: &str, angle: &str) -> Result<()> {
    match solidcraft_doc::circular_pattern_places(&s.doc.evaluation_values(), count, angle) {
        Some((instances, 1)) if instances > 1 => {
            Err(bad(cmd, "`angle` puts every copy on the original: 360 deg spaces them evenly round the axis (a negative angle runs the other way)"))
        }
        _ => Ok(()),
    }
}

/// Transform of `consumer` relative to the lowest common ancestor of `consumer` and the profile
/// sketch's component at authoring time, when the two components differ and `consumer` is not an
/// ancestor of the sketch's component. For a Boundary Fill, the first tool or plane of another
/// component takes the sketch's part; `st` is the model the feature starts from. Stored on `Feature::profile_frame` so later moves or joints
/// on `consumer` carry the built body rigidly with it while moves of the sketch's own component
/// still propagate.
pub(super) fn cross_component_profile_frame_for(
    s: &Session,
    consumer: u64,
    kind: &FeatureKind,
    st: &solidcraft_doc::ModelState,
) -> Option<solidcraft_doc::Mat> {
    let owner = solidcraft_doc::frame_source(&s.doc, st, consumer, kind)?.component;
    if owner == consumer {
        return None;
    }
    let placed = s.placed_document();
    let lca = placed.common_ancestor(consumer, owner);
    if consumer == lca {
        return None;
    }
    let (consumer_world, lca_world) = if consumer == s.active_component {
        (s.active_component_frame(), active_ancestor_frame(s, &placed, lca))
    } else {
        (placed.component_transform(consumer), placed.component_transform(lca))
    };
    let lca_inv = solidcraft_doc::mat_inverse(&lca_world)?;
    let consumer_in_lca = solidcraft_doc::mat_mul(&lca_inv, &consumer_world);
    solidcraft_doc::is_placement(&consumer_in_lca).then_some(consumer_in_lca)
}

/// Where the component `ancestor`, the active component's or above it, is shown: along the
/// occurrence path the active component was activated at, else at its first placement.
pub(crate) fn active_ancestor_frame(s: &Session, placed: &solidcraft_doc::Document, ancestor: u64) -> solidcraft_doc::Mat {
    if ancestor == 0 {
        solidcraft_doc::IDENTITY
    } else if let Some(path) = &s.active_occurrence_path
        && let Some(pos) = path.iter().position(|occ_id| s.doc.occurrences.iter().any(|o| o.id == *occ_id && o.component == ancestor))
        && let Ok(p) = s.occurrence_placement(&path[..=pos])
        && p.component == ancestor
    {
        p.world
    } else {
        placed.component_transform(ancestor)
    }
}

fn cross_component_profile_frame(s: &Session, kind: &FeatureKind) -> Option<solidcraft_doc::Mat> {
    cross_component_profile_frame_for(s, s.active_component, kind, &s.model.state())
}

pub(super) fn add_feature(s: &mut Session, p: &Value, kind: FeatureKind) -> Result<Value> {
    add_feature_in(s, p, kind, true)
}

/// For each of an edge flange's `edges`, named `names` in the model `st` before it, which edge of
/// the flange being edited, `old`, it is (see [`FeatureKind::SheetFlange`]); `None` for a new
/// pick. The one at its point, else one whose name finds it there now (where `timeline.redefine`
/// moves the point a window sends back), else, `by_name`, one with its name. Two pieces of an end
/// can share a name, so a name alone comes last.
fn flange_edges_it_had(
    st: &solidcraft_doc::ModelState,
    old: Option<&solidcraft_doc::Feature>,
    edges: &[solidcraft_doc::FlangeEdge],
    names: &[String],
    by_name: bool,
) -> Vec<Option<usize>> {
    let had = old.and_then(|f| match &f.kind {
        FeatureKind::SheetFlange { edges, .. } => Some((edges, &f.edge_names)),
        _ => None,
    });
    edges
        .iter()
        .enumerate()
        .map(|(k, e)| {
            let (was, was_named) = had?;
            let point = e.point.0;
            let named = |j: usize| was_named.get(j).filter(|n| !n.is_empty());
            let found_here = |(j, o): (usize, &solidcraft_doc::FlangeEdge)| {
                named(j).is_some_and(|n| {
                    st.bodies.iter().any(|b| solidcraft_doc::naming::find_edge(b, n, o.point.0).is_ok_and(|at| at.dist(point) < 1e-6))
                })
            };
            was.iter()
                .position(|o| o.point.0.dist(point) < 1e-9)
                .or_else(|| was.iter().enumerate().position(found_here))
                .or_else(|| (0..was.len()).find(|j| by_name && named(*j).is_some_and(|n| names.get(k) == Some(n))))
        })
        .collect()
}

/// An edge flange's `open_picks` for its `edges`, named `names` in the model `st` before it (see
/// [`FeatureKind::SheetFlange`]). Each is a new pick, save one that the flange being edited,
/// `old`, already has, which stays as it was there ([`flange_edges_it_had`]).
pub(super) fn flange_open_picks(
    st: &solidcraft_doc::ModelState,
    old: Option<&solidcraft_doc::Feature>,
    edges: &[solidcraft_doc::FlangeEdge],
    names: &[String],
) -> Vec<bool> {
    let had = old.and_then(|f| match &f.kind {
        FeatureKind::SheetFlange { open_picks, .. } => Some(open_picks),
        _ => None,
    });
    let same = flange_edges_it_had(st, old, edges, names, true);
    let open: Vec<bool> = same.into_iter().map(|j| j.is_none_or(|j| had.is_some_and(|open| open.get(j) == Some(&true)))).collect();
    // All read as before is saved as nothing, so an edit of an older flange adds no key.
    if open.contains(&true) { open } else { Vec::new() }
}

/// An edge flange's `setback_from` for its `edges`, as [`flange_open_picks`] has its `open_picks`:
/// an edge the flange already had keeps what it says, and a new pick says what it is measured from
/// now ([`solidcraft_doc::new_setback_from`], #46502). The same edge picked at another place is a
/// new pick: that is how a flange that ran into the other one before is put right.
pub(super) fn flange_setback_from(
    st: &solidcraft_doc::ModelState,
    old: Option<&solidcraft_doc::Feature>,
    edges: &[solidcraft_doc::FlangeEdge],
    names: &[String],
) -> Vec<[solidcraft_doc::SetbackFrom; 2]> {
    let had = old.and_then(|f| match &f.kind {
        FeatureKind::SheetFlange { setback_from, .. } => Some(setback_from),
        _ => None,
    });
    let same = flange_edges_it_had(st, old, edges, names, false);
    let from: Vec<_> = (edges.iter().zip(same).enumerate())
        .map(|(k, (e, same))| match same {
            Some(j) => had.and_then(|from| from.get(j)).copied().unwrap_or_default(),
            None => solidcraft_doc::new_setback_from(st, names.get(k), e.point.0),
        })
        .collect();
    if from.iter().flatten().all(|from| *from == solidcraft_doc::SetbackFrom::AsSaved) { Vec::new() } else { from }
}

/// Whether the edge flange `old`, edited into `new`, stays on its sheet in the model `st` before
/// it. On another sheet its edges are new picks, wherever they are (#34762). Where either finds no
/// sheet nothing tells, and it counts as staying.
pub(super) fn flange_stays_on_sheet(
    s: &Session,
    st: &solidcraft_doc::ModelState,
    old: &solidcraft_doc::Feature,
    new: &solidcraft_doc::Feature,
) -> bool {
    let on = |f| s.doc.flange_sheet_body(st, f);
    on(old).zip(on(new)).is_none_or(|(was, now)| was == now)
}

/// Bare lengths typed in an inch (or cm…) design mean that unit: `kind`'s inputs with it written
/// out, as the feature is made and as a preview of it is read.
pub(super) fn in_design_units(s: &Session, kind: &mut FeatureKind) {
    if s.doc.units.trim() != "mm" {
        for (_, e, k) in kind.inputs_mut() {
            *e = s.doc.with_design_unit(e, k).into();
        }
        // A clearance hole's record of its fields' texts (#36051), lengths all, as they are.
        let lengths: Vec<String> = kind.hole_record_texts_mut().map(|e| s.doc.with_design_unit(e, solidcraft_doc::expr::Kind::Length)).collect();
        kind.hole_record_texts_mut().zip(lengths).for_each(|(e, new)| *e = new);
    }
}

/// A constructor whose persistent attachment is already authored in the active frame.
pub(super) fn add_feature_local(s: &mut Session, p: &Value, kind: FeatureKind) -> Result<Value> {
    add_feature_in(s, p, kind, false)
}

/// Reverse normal of a construction plane, Reverse direction of a construction axis (#30164):
/// `reverse: true` makes the plane face, or the axis point, the other way, so what is built on it
/// follows. The plane is saved as itself seen from its other side, the axis with `reverse`. Other
/// features' own `reverse` (a dome's) is theirs.
fn reverse_construction(p: &Value, kind: &mut FeatureKind) -> Result<()> {
    if !matches!(kind, FeatureKind::ConstructionPlane { .. } | FeatureKind::ConstructionAxis { .. }) {
        return Ok(());
    }
    let reverse = match p.get("reverse") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(reverse)) => *reverse,
        Some(_) => return Err(EngineError::Other("`reverse` must be true or false".into())),
    };
    match kind {
        FeatureKind::ConstructionPlane { plane } if reverse => *plane = plane.clone().reversed(),
        FeatureKind::ConstructionAxis { reverse: reversed, .. } => *reversed = reverse,
        _ => {}
    }
    Ok(())
}

/// The body names a command is given, as `body.rename` keeps a name: without the spaces around it
/// (a blank one is no name, so the body takes its default one), at most 128 characters and no
/// control character (a line break, a tab). A name with spaces around it showed in the browser as
/// the one without them, so a second body could look the same, and a name typed without them found
/// no body.
pub(super) fn checked_body_names(names: &mut [String]) -> std::result::Result<(), String> {
    for n in names.iter_mut() {
        let trimmed = n.trim();
        if trimmed.chars().count() > super::browser::MAX_BODY_NAME || super::browser::body_name_has_control(trimmed) {
            return Err(format!(
                "body name {trimmed:?} must be at most {} characters, without control characters (a line break, a tab)",
                super::browser::MAX_BODY_NAME
            ));
        }
        if trimmed.len() != n.len() {
            *n = trimmed.to_string();
        }
    }
    Ok(())
}

/// `add_feature`; `world` is false when `kind` is already in the active component's frame.
pub(super) fn add_feature_in(s: &mut Session, p: &Value, kind: FeatureKind, world: bool) -> Result<Value> {
    let name = str_(p, "name");
    // Body names as `body.rename` gives them: a longer one cannot hold a sketch on its faces, and
    // one with a control character leaves a design that does not save once an Emboss keeps it.
    // `body_names` takes one name as well as a list, so both forms are checked.
    // A value of the wrong type is refused where the names are read below, after the other
    // parameters, so which error comes first does not change.
    let mut given = string_list(UNKNOWN_COMMAND, p, "body_names").unwrap_or_default();
    given.extend(str_(p, "body_name").map(str::to_string));
    checked_body_names(&mut given).map_err(EngineError::Other)?;
    // What a join makes of pieces that share no face (`Touching`): separate unless asked.
    let touching = match p.get("touching") {
        None | Some(Value::Null) => Touching::Separate,
        Some(v) => v.as_str().and_then(Touching::parse).ok_or_else(|| EngineError::Other("`touching` must be separate or one_body".into()))?,
    };
    // A cut that keeps the material it removes as new bodies (#29393).
    let keep_removed = match p.get("keep_removed") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(keep)) => *keep,
        Some(_) => return Err(EngineError::Other("`keep_removed` must be true or false".into())),
    };
    if keep_removed && !solidcraft_doc::keeps_removed_material(&kind) {
        return Err(EngineError::Other("`keep_removed` needs a cut: a feature with operation cut that makes its own tool".into()));
    }
    // A body that is gone and still keeps its material or another setting under a name given here
    // moves aside with them, so the new body starts clean (#41597). One that can't move leaves the
    // new body a numbered name (below).
    if s.redefining.is_none() {
        for name in given.iter().filter(|n| !n.is_empty()) {
            super::browser::move_recorded_body_aside(s, UNKNOWN_COMMAND, name, &[]);
        }
    }
    let mut kind = kind;
    reverse_construction(p, &mut kind)?;
    // The bodies before the feature, to say which ones it changed or removed.
    let before = s.model.state();
    let shown = shown_among_hidden(s, &before);
    // Commands speak world coordinates; the feature is authored in the active component.
    if world {
        super::component::to_active_frame(s, &mut kind);
    }
    if let FeatureKind::ConstructionPlane { plane } = &mut kind {
        super::construct::attach(s, p, UNKNOWN_COMMAND, plane)?;
    }
    super::component::pin_picked_placements(s, &mut kind);
    in_design_units(s, &mut kind);
    // Profiles picked by index are kept by the curves around them: a recompute can renumber a
    // sketch's profiles (a face sketch's projected outline rebuilt), never the curves.
    check_drawn_material(&kind, "profiles")?;
    stable_profiles(s, &mut kind, exact_regions(p))?;
    stable_patch_loops(s, &mut kind);
    // Blends remember where their edges sat, to find them again after upstream edits.
    let (refs, names) = match &kind {
        FeatureKind::Fillet { edges, body, .. } | FeatureKind::Chamfer { edges, body, .. } | FeatureKind::Dogbone { edges, body, .. }
            if !edges.is_empty() =>
        {
            let st = s.model.state();
            (
                solidcraft_doc::edge_refs(&st, body, &solidcraft_doc::plain(edges)),
                solidcraft_doc::edge_names_for(&st, body, &solidcraft_doc::plain(edges)),
            )
        }
        // A path along a body's edges follows each edge by name, as a blend does (#35212).
        kind if kind.edge_path().is_some() => (Vec::new(), solidcraft_doc::edge_path_names(&s.doc, &s.model.state(), s.active_component, kind)),
        // Sheet metal edges are named by the sheet model.
        FeatureKind::SheetFlange { edges, body, .. } => {
            let points: Vec<_> = edges.iter().map(|e| e.point).collect();
            (
                Vec::new(),
                solidcraft_doc::sheet::flange_edge_names_for(&s.doc, &s.model.state(), body, s.active_component, &solidcraft_doc::plain(&points)),
            )
        }
        FeatureKind::SheetHem { edges, body, .. } => (
            Vec::new(),
            solidcraft_doc::sheet::sheet_edge_names_for(&s.doc, &s.model.state(), body, s.active_component, &solidcraft_doc::plain(edges)),
        ),
        FeatureKind::SheetPath { edge, body, .. } => (
            Vec::new(),
            solidcraft_doc::sheet::sheet_edge_names_for(&s.doc, &s.model.state(), body, s.active_component, std::slice::from_ref(&edge.0)),
        ),
        // A hole's reference edges (#37) are edges of the body it is drilled into.
        FeatureKind::Hole { position, references, .. } if !references.is_empty() => {
            let edges: Vec<Vec3> = references.iter().map(|r| r.edge.0).collect();
            (Vec::new(), solidcraft_doc::hole_reference::reference_edge_names(&s.model.state(), position.0, &edges))
        }
        // A cylinder's (#6380) or a cone's (#24230) reference edges are edges of the body it stands on.
        FeatureKind::Cylinder { base, references, .. } | FeatureKind::Cone { base, references, .. } if !references.is_empty() => {
            (Vec::new(), solidcraft_doc::hole_reference::cylinder_edge_names(&s.model.state(), base, references))
        }
        // A conversion's bend edges are edges of the body it converts.
        FeatureKind::SheetConvert { body, bends, .. }
        | FeatureKind::SheetSurfaceConvert { body, bends, .. }
        | FeatureKind::SheetRecognize { body, bends, .. }
            if !bends.is_empty() =>
        {
            (Vec::new(), solidcraft_doc::sheet::bend_edge_names(&s.model.state(), body, &solidcraft_doc::plain(bends)))
        }
        // A patch on edges, a boundary surface through edges and an extension find them again by
        // name when a change before them moves them (#33103, #37145), and tell by where the edge was
        // whether it is the one picked (#37158). Redefined, they keep both for a pick sent as it was
        // saved. The Extend window sends an edge the feature has gone over to as a new pick, by the
        // point it shows it at.
        FeatureKind::Patch { .. } | FeatureKind::SurfaceNetwork { .. } | FeatureKind::SurfaceExtend { .. } => {
            let old = s.redefining.and_then(|id| s.doc.feature(id));
            solidcraft_doc::surface_edge_picks(&s.doc, &s.model.state(), s.active_component, &kind, false, old)
        }
        _ => (Vec::new(), Vec::new()),
    };
    // A hem or path flange redefined keeps the names of the picks it leaves where they were, so
    // the edit window never moves it by sending its saved points back (#31498).
    let (refs, names) = match s.redefining.and_then(|id| s.doc.feature(id)) {
        // A patch whose loop is sent as it was saved keeps that loop (#41739).
        Some(old) if matches!(kind, FeatureKind::Patch { .. }) => {
            solidcraft_doc::patch_picks_kept(&s.doc, &s.model.state(), s.active_component, old, &kind, (refs, names))
        }
        Some(old) => (refs, super::edit::sheet_pick_names(old, &kind, names)),
        None => (refs, names),
    };
    // An edge flange's new picks are refused on an edge a corner closes (#34762); an edit keeps
    // how the edges it had are read.
    if matches!(kind, FeatureKind::SheetFlange { .. }) {
        let st = s.model.state();
        let edited = s.redefining.and_then(|id| s.doc.feature(id)).filter(|old| {
            let new = solidcraft_doc::Feature { kind: kind.clone(), edge_names: names.clone(), component: s.active_component, ..(*old).clone() };
            flange_stays_on_sheet(s, &st, old, &new)
        });
        if let FeatureKind::SheetFlange { edges, open_picks, setback_from, .. } = &mut kind {
            *open_picks = flange_open_picks(&st, edited, edges, &names);
            *setback_from = flange_setback_from(&st, edited, edges, &names);
        }
    }
    let face_names = {
        let pts = kind.face_points();
        if let FeatureKind::Emboss { face: Some(face), .. } = &kind {
            let state = s.model.state();
            let body = state.body(&face.body).ok_or_else(|| EngineError::Other("selected cylinder body no longer exists".into()))?;
            let frame = face.body_frame(&s.doc, body).map_err(|e| EngineError::Other(e.to_string()))?;
            let inverse = solidcraft_doc::mat_inverse(&frame).ok_or_else(|| EngineError::Other("invalid cylinder placement".into()))?;
            let at = solidcraft_doc::apply_point(&solidcraft_doc::mat_mul(&inverse, &s.active_component_frame()), face.at.0);
            let mut scoped = solidcraft_doc::ModelState::default();
            scoped.bodies.push(body.clone());
            let names = solidcraft_doc::naming::face_names_at(&scoped, &[at]);
            if names.len() != 1 || names.first().is_none_or(|name| name.is_empty()) {
                return Err(EngineError::Other("selected cylinder face has no persistent identity".into()));
            }
            names
        } else if let FeatureKind::TransformFace { body, face, .. } = &kind {
            // Never recapture a named pick from a point or borrow an unnamed face's identity
            // from a coincident neighbour. Store the name on the input body alone.
            let name = str_(p, "face").map(str::to_owned).or_else(|| {
                let owner = before.body(body)?;
                let index = owner.body.face_at_point(face.0).ok().flatten()?;
                owner.picked_face_name(index, face.0)
            });
            vec![name.ok_or_else(|| bad("solid.transform_face", "the picked face has no persistent name"))?]
        } else if pts.is_empty() {
            Vec::new()
        } else if matches!(kind, FeatureKind::Hole { .. }) {
            hole_face_names(s, p, &kind)?
        } else {
            let mut names = solidcraft_doc::face_point_names(&s.doc, &s.model.state(), &kind, s.active_component)?;
            super::face::name_on_picked_bodies(&s.model.state(), &kind, p.get("faces"), &mut names);
            names
        }
    };
    // Primitives have no `targets` of their own: their `targets` are the bodies taking part (#259).
    let primitive = matches!(
        kind,
        FeatureKind::Box { .. }
            | FeatureKind::Cylinder { .. }
            | FeatureKind::Sphere { .. }
            | FeatureKind::Torus { .. }
            | FeatureKind::Cone { .. }
            | FeatureKind::Wedge { .. }
    );
    let participant_feature_cmd = primitive || matches!(kind, FeatureKind::Hole { .. });
    let participant_features = if participant_feature_cmd { feature_body_refs(s, p, "target_features", UNKNOWN_COMMAND)? } else { Vec::new() };
    let (participants, key) = match string_list(UNKNOWN_COMMAND, p, "participants")? {
        v if v.is_empty() && primitive => (string_list(UNKNOWN_COMMAND, p, "targets")?, "targets"),
        v => (v, "participants"),
    };
    if !participant_features.is_empty() && participants.iter().any(|b| b == "*") {
        return Err(EngineError::Other("cannot combine `\"*\"` with `target_features`".into()));
    }
    let part_scope = matches!(participants.as_slice(), [one] if one.starts_with(solidcraft_doc::PART_SCOPE));
    if participants.len() > 10_000 || (!part_scope && participants.iter().any(|b| b != "*" && s.model.state().body(b).is_none())) {
        return Err(EngineError::Other(format!("`{key}` must list existing bodies")));
    }
    // A cut or intersect made where the active component has no body of its own (a sketch in
    // the assembly's root, cutting through the parts, #1234), or only mesh bodies (#33717), would
    // have nothing to work on: it takes part in every body instead, which it changes only where
    // it meets them. An extrude's own operation counts too: an automatic one that came out as a
    // cut (#3223); and so does a hole, which is always a cut (one at the points of a sketch on a
    // nested part's face).
    let participants = if participants.is_empty()
        && !primitive
        && kind.target_features().is_empty()
        && participant_features.is_empty()
        && (matches!(str_(p, "operation").and_then(Operation::parse), Some(Operation::Cut | Operation::Intersect))
            || matches!(&kind, FeatureKind::Extrude { operation: Operation::Cut | Operation::Intersect, .. } | FeatureKind::Hole { .. }))
        && s.cut_takes_every_body(&s.model.state())
    {
        vec!["*".to_string()]
    } else {
        participants
    };
    // An extrude's Join, Cut or Intersect with no bodies picked changes the bodies of the active
    // component that are shown, never a hidden one (#2464). The shown ones are kept as its
    // participants, so showing or hiding bodies later doesn't change the model. Not with
    // `all_bodies_touched`, the Extrude window's All: every body, hidden or not.
    let all_touched = p.get("all_bodies_touched").and_then(Value::as_bool) == Some(true);
    let participants = match &kind {
        FeatureKind::Extrude { operation, targets, target_features, .. }
            if *operation != Operation::NewBody && participants.is_empty() && targets.is_empty() && target_features.is_empty() && !all_touched =>
        {
            match shown_scope_for(s, *operation) {
                // An empty list would mean every body, hidden ones included.
                Some(shown) if shown.is_empty() => {
                    return Err(EngineError::Other("no shown solid body to change: show one, or name the bodies".into()));
                }
                shown => shown.unwrap_or_default(),
            }
        }
        _ => participants,
    };
    if matches!(kind, FeatureKind::ConstructionPlane { .. })
        && let Some(n) = name
    {
        check_plane_name(n, "construct.plane")?;
    }
    let profile_frame = cross_component_profile_frame(s, &kind);
    // A Frame Member made now names its tube faces by what each was built from (#23812).
    let section_face_order = matches!(kind, FeatureKind::FrameMember { .. });
    // ... and makes one wall of each smooth run of free-form section segments (#33294).
    let section_whole_sides = section_face_order;
    // ... and keeps the same of two equal pieces whichever way its line is drawn (#44401).
    let equal_piece_by_place = section_face_order;
    let continuous_pipe_seat = matches!(&kind, FeatureKind::FrameTrim { to, .. }
        if to.iter().filter(|t| matches!(t, solidcraft_doc::frame::TrimTarget::Member { side: None, .. })).nth(1).is_some());
    // A Tab and Slot made now keeps its plates' face history (#26957).
    let plate_face_history = matches!(kind, FeatureKind::TabSlot { .. });
    // A Boundary Surface through a curve network made now names its face from history (#41287).
    let network_face_history = matches!(kind, FeatureKind::SurfaceNetwork { .. });
    let one_piece = solidcraft_doc::offset_face_names_one_piece(&s.model.state(), &kind, &face_names);
    // A picked sheet of a Midsurface keeps the walls it is between (#39192).
    let sheet_walls = solidcraft_doc::sheet_walls(&s.doc, &s.model.state(), &kind, &face_names, s.active_component);
    let lacks_rim_anchors = s.model.lacks_rim_anchors();
    let edited_fill = s.redefining.and_then(|id| s.doc.feature(id)).filter(|f| matches!(f.kind, FeatureKind::BoundaryFill { .. })).cloned();
    let comp = s.active_component;
    let id = s.doc_mut().add_feature_in(kind, name, comp)?;
    if let Some(f) = s.doc_mut().feature_mut(id) {
        f.section_face_order = section_face_order;
        f.section_whole_sides = section_whole_sides;
        f.equal_piece_by_place = equal_piece_by_place;
        f.continuous_pipe_seat = continuous_pipe_seat;
        f.sheet_walls = sheet_walls;
        f.plate_face_history = plate_face_history;
        f.network_face_history = network_face_history;
        // A cut, a join or a split made now gives a body's name to its largest piece (#29302, #37253, #39553).
        f.name_kept_by = solidcraft_doc::records_kept_piece(f).then(Vec::new);
        f.participants = participants;
        f.participant_features = participant_features;
        f.touching = touching;
        f.keep_removed = keep_removed;
        f.edge_refs = refs;
        f.edge_names = names;
        f.settle_extension_names(None, lacks_rim_anchors);
        f.face_names = face_names;
        f.plain_face_names = false;
        f.piece_face_names = one_piece;
        f.exact_box_pick = false;
        f.profile_frame = profile_frame;
    }
    // Made before the history marker, it would stay where a plane on a face that comes after the
    // marker was saved, not follow the plane. An edit checks its own (`edit::refuse_later_face_plane`).
    if s.redefining.is_none()
        && let Some(f) = s.doc.feature(id)
        && let Some(plane) = s.doc.later_face_plane(f.kind.referenced_features(), id)
    {
        return Err(EngineError::Other(format!("{plane} is after the history marker: roll the history forward past it first")));
    }
    if let Some(cells) = super::features_more::picked_fill_cells(s, &s.doc, &before, id, edited_fill.as_ref()) {
        super::features_more::keep_fill_cells(s.doc_mut().feature_mut(id), cells);
    }
    s.doc_mut().name_feature_inputs(id);
    let mut names = string_list(UNKNOWN_COMMAND, p, "body_names")?;
    if let Some(b) = str_(p, "body_name") {
        names.insert(0, b.to_string());
    }
    // As `body.rename` keeps a name: a later feature that names the body gives what the browser shows.
    checked_body_names(&mut names).map_err(EngineError::Other)?;
    // With the history rolled back, a name a feature after the marker gives its body is numbered
    // as a second body of that name is (`B (2)`): rolled forward, the new body would otherwise take
    // the name and the later features that name it, and the later body would be renamed. So is the
    // name of a body that is gone, still keeps its settings and could not move aside (#41597).
    let later = if names.is_empty() {
        Default::default()
    } else if s.redefining.is_some() {
        super::clipboard::later_body_names(s)
    } else {
        super::clipboard::taken_body_names(s)
    };
    let gone = if later.is_empty() || s.redefining.is_some() { Default::default() } else { super::clipboard::gone_body_names(s) };
    let mut renumbered = Vec::new();
    if !later.is_empty() {
        let state = s.model.state();
        // An Extrude numbers a name another body has (`Rib (2)`) as it builds, where it can't see
        // that a body of that number is gone and keeps its material: it is numbered here then.
        let extrude = s.doc.feature(id).is_some_and(|f| matches!(f.kind, FeatureKind::Extrude { .. }));
        let numbered = |n: &str| {
            later.contains(n)
                || (extrude && state.body(n).is_some() && later.iter().any(|l| solidcraft_doc::disambiguated_body_name_base(l) == Some(n)))
        };
        let mut taken: Vec<String> = names.iter().filter(|n| n.is_empty() || !numbered(n)).cloned().collect();
        for n in names.iter_mut().filter(|n| !n.is_empty() && numbered(n)) {
            let free = solidcraft_doc::copy_name(n, |c| later.contains(c) || state.body(c).is_some() || taken.iter().any(|t| t == c));
            if free.chars().count() > super::browser::MAX_BODY_NAME {
                return Err(EngineError::Other(format!(
                    "body name `{n}` is kept for another body of the history, and with a number it is longer than {} characters; choose a shorter name",
                    super::browser::MAX_BODY_NAME
                )));
            }
            if gone.contains(n) {
                renumbered
                    .push(format!("`{n}` still keeps the material or other settings of a body that is gone, so the new body is called `{free}`"));
            }
            *n = free;
            taken.push(n.clone());
        }
    }
    if !names.is_empty()
        && let Some(f) = s.doc_mut().feature_mut(id)
    {
        if f.keep_removed {
            // A cut that keeps what it removes names the bodies of that material (#29393), in a
            // list of their own: the pieces it splits a body into keep theirs.
            f.kept_names = names.clone();
            f.requested_kept_names = solidcraft_doc::Feature::requests(&names);
        } else {
            f.body_names = names.clone();
            f.requested_body_names = names.clone();
            while f.requested_body_names.last().is_some_and(String::is_empty) {
                f.requested_body_names.pop();
            }
        }
    }
    // A revolve To a plane through its axis stores the point it turns to, not the plane's origin
    // (#8527). Where it can't be found the revolve's own build says why.
    let to_plane = s.doc.feature(id).filter(|f| matches!(f.kind, FeatureKind::Revolve { to_ref: Some(_), .. })).and_then(|f| {
        let (vals, _) = s.doc.param_values();
        solidcraft_doc::revolve_to_plane_point(&s.doc, &vals, &before, f).ok().flatten()
    });
    if let Some(point) = to_plane
        && let Some(FeatureKind::Revolve { to, .. }) = s.doc_mut().feature_mut(id).map(|f| &mut f.kind)
    {
        *to = Some(FacePick(point));
    }
    s.active_sketch = None;
    s.sketching_view = None;
    if s.construct_only {
        // `timeline.redefine` builds the edited feature itself (`Session::construct_only`).
        return Ok(json!({ "feature": id }));
    }
    // An edit that leaves a saved recognition as it was is judged as that one is: it keeps its
    // compatibility behaviour, a warning instead of a refusal, until its definition changes.
    if let Some(saved) = s.redefining.and_then(|old| s.doc.feature(old))
        && matches!(saved.kind, FeatureKind::SheetRecognize { .. })
        && !saved.require_sheet_faces
        && s.doc.feature(id).is_some_and(|made| made.kind == saved.kind)
        && let Some(made) = s.doc_mut().feature_mut(id)
    {
        made.require_sheet_faces = false;
    }
    s.refresh();
    // A feature that makes more bodies than it was given names (a multi-profile extrude with one
    // `body_name`) has the rest numbered after the first by the evaluator: `Ribs`, `Ribs (2)`,
    // `Ribs (3)`… (#266, #373). They are stored on the feature, so recomputes and saved designs
    // keep them even when the profiles are later picked in another order.
    // Pattern layouts pin each made name in its own slot after this command. Compacting
    // them here would give a skipped copy the next copy's name on a fresh evaluation.
    if names.first().is_some_and(|n| !n.trim().is_empty()) && !keep_removed && s.model.state().pattern_body_layout(id).is_none() {
        let made: Vec<String> = s.model.state().bodies.iter().filter(|b| b.feature == id).map(|b| b.name.clone()).collect();
        if made.len() > names.len() {
            // The names stored are the ones the evaluation just gave the bodies: no result
            // changes, so the results keep their fingerprints and the refresh after the command
            // builds nothing again (as `Session::pin_body_names` stores names). A multi-profile
            // extrude used to be built, and its bodies checked, twice.
            let keep = s.model.pinned_prefix(&s.doc, &[id]);
            if let Some(f) = s.doc_mut().feature_mut(id) {
                f.body_names = made;
            }
            s.model.refingerprint_shared(&s.doc, keep);
        }
    }
    let mut reply = feature_reply(s, id, &before, false)?;
    // A script that goes on with the name it gave would find no body.
    if !renumbered.is_empty() {
        let warnings = reply["warning"].as_str().map(str::to_string).into_iter().chain(renumbered);
        reply["warning"] = Value::from(warnings.collect::<Vec<_>>().join("; "));
    }
    show_joined(s, id, &before, &shown);
    Ok(reply)
}

/// The names of the bodies of `st` that are shown, for [`show_joined`]; empty when no body is
/// hidden, as nothing needs showing then.
fn shown_among_hidden(s: &Session, st: &solidcraft_doc::ModelState) -> std::collections::HashSet<String> {
    if s.visibility.hidden_bodies.is_empty() {
        return Default::default();
    }
    st.bodies.iter().filter(|b| s.body_visible(&b.name)).map(|b| b.name.clone()).collect()
}

/// A Join keeps the name of the first body it meets, a hidden one too, and what is hidden goes by
/// name. Where the new Join `id` took a body of `shown` into a hidden one, the joined body is
/// shown, so the body worked on does not vanish from the view (#28150). A hidden body that only
/// gained the feature's own material stays hidden.
fn show_joined(s: &mut Session, id: u64, before: &solidcraft_doc::ModelState, shown: &std::collections::HashSet<String>) {
    // A Combine's operation is its own field: `feature_operation` leaves it out on purpose.
    let operation = s.doc.feature(id).and_then(|f| match &f.kind {
        FeatureKind::Combine { operation, .. } => Some(*operation),
        _ => solidcraft_doc::feature_operation(f),
    });
    if shown.is_empty() || operation != Some(Operation::Join) {
        return;
    }
    let after = s.model.state();
    let taken: Vec<_> = before.bodies.iter().filter(|b| shown.contains(&b.name) && after.body(&b.name).is_none()).collect();
    if taken.is_empty() {
        return;
    }
    let grown: Vec<_> = after
        .bodies
        .iter()
        .filter(|b| s.visibility.hidden_bodies.contains(&b.name) && before.body(&b.name).is_some_and(|was| !was.body.same(&b.body)))
        .collect();
    // Which grown bodies took a body in: those that hold its material now. A hidden body that
    // only gained a tool's material, while another tool merged shown bodies, stays hidden. One
    // that can't be told is shown.
    let holds = |b: &solidcraft_doc::ModelBody| taken.iter().any(|t| b.body.meets(&t.body).unwrap_or(true));
    let joined: Vec<&str> = grown.iter().filter(|b| holds(b)).map(|b| b.name.as_str()).collect();
    if !joined.is_empty() {
        s.visibility.hidden_bodies.retain(|n| !joined.contains(&n.as_str()));
        s.refresh_display();
    }
}

/// The reply of a command that made or changed (`existing`) the feature `id`, evaluated now: the feature's
/// error if it fails, else the bodies it made and the ones it changed or removed since `before`. An existing
/// feature's bodies count as made only when they are new, and as changed when their geometry is.
pub(super) fn feature_reply(s: &mut Session, id: u64, before: &solidcraft_doc::ModelState, existing: bool) -> Result<Value> {
    let r = s.model.result(id).cloned();
    // A session that keeps failed features (#34504) keeps a new one that fails, and says why.
    let mut failure = None;
    if let Some(r) = &r
        && let Some(e) = r.error.clone()
    {
        if existing || !s.keep_failed_features {
            return Err(EngineError::of_feature(r, e));
        }
        failure = Some(e);
    }
    // A sheet metal body is rebuilt from its sheet features, so a change another feature made to
    // it (a pad, a fillet) is lost when a later sheet feature runs (not supported yet). A new
    // feature that would lose one is refused, naming it, instead of going on with a warning
    // (#18292). Designs that already have such a feature open and evaluate as before.
    let lost = before.surface_sheets.iter().find_map(|old| {
        let lost = old.altered_by.as_ref()?;
        let dropped = s.model.state().surface_sheets.iter().any(|now| now.body == old.body && now.altered_by.is_none());
        dropped.then(|| (old.body.clone(), lost.clone(), old.kept_as_saved.as_ref().map(|_| old.kept_refusal())))
    });
    // A body kept as it was saved is no feature's change to move: this version's body
    // takes the feature.
    if let Some((_, _, Some(kept))) = &lost {
        return Err(EngineError::Other(kept.clone()));
    }
    if let Some((body, lost, None)) = lost {
        return Err(EngineError::Other(format!(
            "`{body}` is rebuilt from its sheet metal features, which would lose what {lost} changed (not supported yet): \
             add {lost} after the sheet metal features, or remove it"
        )));
    }
    let st = s.model.state();
    let bodies: Vec<String> = st.bodies.iter().map(|b| b.name.clone()).collect();
    // The bodies this feature made (#374), changed and removed since `before`.
    let changes = Session::body_changes(id, before, &st, existing);
    let old: std::collections::HashSet<&str> = before.bodies.iter().map(|b| b.name.as_str()).collect();
    let pieces: Vec<(String, String)> =
        st.bodies.iter().filter(|b| !old.contains(b.name.as_str())).filter_map(|b| b.split_from.clone().map(|from| (b.name.clone(), from))).collect();
    carry_looks(s, &pieces);
    carry_plastic_rules(s, &pieces);
    let taken_in = taken_in_by_join(s, id, before, &changes.removed);
    carry_painted_faces(s, before, &pieces, &taken_in)?;
    let split = split_note(&s.model.state(), &pieces);
    let fname = s.doc.feature(id).map(|f| f.name.clone()).unwrap_or_default();
    // A warning (a reference found again elsewhere, a reduced radius) is part of
    // the reply: a script or an agent sees it without asking the timeline (#616).
    // A large Cell Grid says here, once, that it takes a while to cut: not on its timeline row
    // (#32143). A blind hole deeper than its body says here that it goes right through, likewise.
    let past_body = r.as_ref().and_then(|r| r.hole_past_body_note()).map(str::to_string);
    let warning = [r.as_ref().and_then(|r| r.warning.clone()), r.as_ref().and_then(solidcraft_doc::FeatureResult::slow_cut_note), past_body]
        .into_iter()
        .flatten()
        .reduce(|a, b| format!("{a}; {b}"));
    // A join that split pieces touching along an edge, along a line or at a point into bodies of
    // their own says so, with the edit that makes them one body instead.
    let notice = kept_separate_notice(s, id);
    // A new fillet or chamfer says which edge each pick took and how far off the pick was, and
    // warns of a pick that is not on its edge: a point written for an edge an earlier feature
    // removed lands on a neighbour, and a script sees that here, at the step that did it (#31962).
    let picks = if existing { Vec::new() } else { edge_picks(s, id) };
    let warning = [warning, off_edge_warning(&picks)].into_iter().flatten().reduce(|a, b| format!("{a} {b}"));
    // A join is asked to add to its target, so an extra body beside it is one to look at, not only
    // to know of as a cut's pieces are: a script that goes on with the target alone leaves it out,
    // and `run` prints warnings and no notes (#45011).
    let joins = s.doc.feature(id).and_then(solidcraft_doc::feature_operation) == Some(solidcraft_doc::Operation::Join);
    let extra = split.as_ref().filter(|_| joins).map(|split| format!("the join left more than one body. {split}"));
    let warning = [warning, extra].into_iter().flatten().reduce(|a, b| format!("{a}; {b}"));
    let picks = picks
        .into_iter()
        .map(|p| crate::schema::features::PickedEdge {
            pick: [p.pick.x, p.pick.y, p.pick.z],
            body: p.body,
            edge: p.edge,
            index: p.index,
            distance: p.distance,
        })
        .collect();
    let sides = super::surface_boundary::side_reports(s, id);
    let reply = FeatureResult {
        feature: id,
        name: fname,
        bodies,
        created_bodies: changes.created,
        changed_bodies: changes.changed,
        removed_bodies: changes.removed,
        warning,
        component: None,
        notice,
        note: [r.as_ref().and_then(|r| r.hole_start_note_in(&s.doc)), split].into_iter().flatten().reduce(|a, b| format!("{a} {b}")),
        ms: r.as_ref().and_then(solidcraft_doc::FeatureResult::time_ms),
        param_warnings: Vec::new(),
        picks,
        sides,
        broken: None,
        error: failure,
        material: s.doc.feature(id).and_then(super::step_material::text),
        entry: None,
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// The notice for a join feature `id` that kept touching bodies separate, with the edit that
/// makes them one body instead. `None` for a feature that kept none separate or isn't built. A new
/// feature's reply, an edit's and the reads of the timeline all say it from here (#39880).
pub(crate) fn kept_separate_notice(s: &Session, id: u64) -> Option<FeatureNotice> {
    let kept = s.model.result(id)?.state.kept_separate(id)?;
    Some(FeatureNotice {
        message: kept.notice().to_string(),
        contact: kept.id().to_string(),
        action: NoticeAction {
            label: "Make one body".into(),
            command: "timeline.edit".into(),
            params: json!({"feature": id, "set": {"touching": "one_body"}}),
        },
    })
}

/// The edge each edge pick of fillet or chamfer `id` took in the model before it, with the
/// pick's distance from it. Empty for any other feature.
fn edge_picks(s: &Session, id: u64) -> Vec<solidcraft_doc::BlendPick> {
    let Some(feature) = s.doc.feature(id) else { return Vec::new() };
    let (FeatureKind::Fillet { edges, body, .. } | FeatureKind::Chamfer { edges, body, .. }) = &feature.kind else {
        return Vec::new();
    };
    if edges.is_empty() {
        return Vec::new();
    }
    let mut picks = solidcraft_doc::blend_picks(&s.model.state_before(id), body, &solidcraft_doc::plain(edges));
    // The feature keeps its picks in its component's frame (`to_active_frame`); the call gave
    // them in the world, and that is the point it is told of: in a component moved 100 mm, a
    // pick at x 100 would else read x 0, a point the caller never wrote.
    let frame =
        if feature.component == s.active_component { s.active_component_frame() } else { s.placed_document().component_transform(feature.component) };
    if !solidcraft_doc::is_identity(&frame) {
        for pick in &mut picks {
            pick.pick = solidcraft_doc::apply_point(&frame, pick.pick);
        }
    }
    picks
}

/// What to say of the picks that are off the edge they took: farther than a five-hundredth of
/// the body's size (the reach that tells two placements of an edge apart), at least 0.001 mm.
fn off_edge_warning(picks: &[solidcraft_doc::BlendPick]) -> Option<String> {
    let off: Vec<String> = picks
        .iter()
        .filter_map(|p| {
            let d = p.distance.filter(|d| *d > (p.size * 2e-3).max(1e-3))?;
            let edge = if p.edge.is_empty() { format!("edge {}", p.index) } else { format!("`{}`", p.edge) };
            Some(format!(
                "[{}, {}, {}] is {} mm from the edge it took, {edge} of `{}`",
                coord(p.pick.x),
                coord(p.pick.y),
                coord(p.pick.z),
                coord(d),
                p.body
            ))
        })
        .collect();
    (!off.is_empty()).then(|| format!("a pick is not on an edge: {}; check that this is the edge meant", off.join("; ")))
}

/// A coordinate or distance in a message: three decimals, without trailing zeros.
fn coord(v: f64) -> String {
    let t = format!("{v:.3}");
    let t = t.trim_end_matches('0').trim_end_matches('.');
    if t == "-0" || t.is_empty() { "0".into() } else { t.to_string() }
}

/// What a cut or intersect that split bodies into pieces (`(piece, body)`, the pieces new to this
/// feature) tells the user (#29302): each body's pieces with their volumes, the one that keeps the
/// body's name first, so a person or a script notices that later features naming the body reach
/// only that piece. None when nothing was split.
fn split_note(st: &solidcraft_doc::ModelState, pieces: &[(String, String)]) -> Option<String> {
    let mut split: Vec<&str> = pieces.iter().map(|(_, from)| from.as_str()).collect();
    split.dedup();
    split.sort_unstable();
    split.dedup();
    let sentences: Vec<String> = split
        .into_iter()
        .map(|from| {
            let names: Vec<&str> = std::iter::once(from)
                .filter(|from| st.body(from).is_some())
                .chain(pieces.iter().filter(|(_, f)| f == from).map(|(piece, _)| piece.as_str()))
                .collect();
            let shown: Vec<String> = names
                .iter()
                .map(|name| {
                    let volume = st.body(name).filter(|b| b.is_closed()).and_then(|b| b.measure().ok()).map(|m| m.volume);
                    match volume {
                        Some(v) => format!("`{name}` ({} mm³)", show_volume(v)),
                        None => format!("`{name}`"),
                    }
                })
                .collect();
            let listed = match shown.split_last() {
                Some((last, [])) => last.clone(),
                Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
                None => String::new(),
            };
            format!("`{from}` was split into {} bodies: {listed}.", names.len())
        })
        .collect();
    (!sentences.is_empty()).then(|| sentences.join(" "))
}

/// A volume in mm³ for a message: whole cubic millimetres with thousands grouped (19,000), or three
/// decimals below one.
fn show_volume(v: f64) -> String {
    if !v.is_finite() {
        return "?".into();
    }
    if v.abs() < 1.0 {
        return format!("{v:.3}");
    }
    let digits = format!("{:.0}", v.abs());
    let mut grouped = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    if v < 0.0 { format!("-{grouped}") } else { grouped }
}

type FaceProfile = (u64, Option<ProfileSel>, Option<String>);

/// The pieces of cut tubes that Frame Members of `doc` make now and did not make in `before`, each with
/// the body on the line it is cut from: `(piece, body)`. Found by the member each body is
/// ([`solidcraft_doc::frame::members_of_bodies`]), so a renamed piece is not new.
fn late_frame_pieces(
    s: &Session,
    state: &solidcraft_doc::ModelState,
    before: &solidcraft_doc::ModelState,
    doc: &solidcraft_doc::Document,
) -> Vec<(String, String)> {
    use solidcraft_doc::frame;
    // Each body of the feature by the member it is; two pieces that one tube cuts off another share one id.
    let members = |doc: &solidcraft_doc::Document, st: &solidcraft_doc::ModelState, f: &solidcraft_doc::Feature| -> Vec<(String, String)> {
        let bodies: Vec<&str> = st.bodies.iter().filter(|b| b.feature == f.id).map(|b| b.name.as_str()).collect();
        let ids = frame::members_of_bodies(doc, st, f, &bodies).unwrap_or_default();
        ids.into_iter().zip(bodies).filter_map(|(id, body)| Some((id?, body.to_string()))).collect()
    };
    let named_before: std::collections::HashSet<&str> = before.bodies.iter().map(|b| b.name.as_str()).collect();
    let with_new_names: std::collections::HashSet<u64> =
        state.bodies.iter().filter(|b| !named_before.contains(b.name.as_str())).map(|b| b.feature).collect();
    let mut pieces = Vec::new();
    for f in s.doc.features.iter().filter(|f| with_new_names.contains(&f.id) && matches!(f.kind, FeatureKind::FrameMember { .. })) {
        let Some(old) = doc.feature(f.id) else { continue };
        let (was, now) = (members(doc, before, old), members(&s.doc, state, f));
        // Not built then (rolled back, suppressed): which of its pieces are new can't be told.
        if was.is_empty() {
            continue;
        }
        let lines = frame::member_line_ids(state, &f.kind).unwrap_or_default();
        let count = |list: &[(String, String)], id: &str| list.iter().filter(|(i, _)| i == id).count();
        for (id, piece) in now.iter().filter(|(id, piece)| !named_before.contains(piece.as_str()) && count(&now, id) > count(&was, id)) {
            // The line it is cut from: a crossing's later piece is itself among the ids.
            let mut line = id.as_str();
            loop {
                let others: Vec<String> = lines.iter().filter(|l| *l != line).cloned().collect();
                match frame::overlap_parent(&others, line).and_then(|l| line.get(..l.len())) {
                    Some(whole) => line = whole,
                    None => break,
                }
            }
            let body = now.iter().chain(&was).find(|(i, _)| i == line).map(|(_, body)| body.clone());
            pieces.extend(body.filter(|_| line != id).map(|body| (piece.clone(), body)));
        }
    }
    pieces
}

/// A piece an edit splits off later (a step moved, a value changed) is made of what its body was,
/// as a piece of the step that first split it is: it takes the body's physical material and
/// appearance, unless it has its own. So does a piece of a Frame Member's tube that another tube
/// now cuts in two (#42976). `before` is the model and `doc` the design before the edit;
/// a step the edit itself added has given its pieces theirs already. True when something was given.
pub(crate) fn carry_looks_to_late_pieces(s: &mut Session, before: &solidcraft_doc::ModelState, doc: &solidcraft_doc::Document) -> bool {
    let state = s.model.state();
    let count = |st: &solidcraft_doc::ModelState| {
        let mut n = std::collections::HashMap::<String, usize>::new();
        for from in st.bodies.iter().filter_map(|b| b.split_from.clone()) {
            *n.entry(from).or_default() += 1;
        }
        n
    };
    // Only the marker moved, or a step was suppressed or turned on: nothing was edited, and a piece
    // that comes back keeps what was chosen for it.
    let same_steps =
        doc.features.len() == s.doc.features.len() && doc.features.iter().zip(&s.doc.features).all(|(a, b)| a.id == b.id && a.kind == b.kind);
    let toggled = doc.marker != s.doc.marker || doc.features.iter().zip(&s.doc.features).any(|(a, b)| a.suppressed != b.suppressed);
    if same_steps && toggled && doc.params == s.doc.params {
        return false;
    }
    let had = count(before);
    let now = count(&state);
    let mut pieces = late_frame_pieces(s, &state, before, doc);
    if now.is_empty() && pieces.is_empty() {
        return false;
    }
    let names: std::collections::HashSet<&str> = before.bodies.iter().map(|b| b.name.as_str()).collect();
    let split = state
        .bodies
        .iter()
        .filter_map(|b| b.split_from.clone().map(|from| (b, from)))
        .filter(|(b, _)| !names.contains(b.name.as_str()) && doc.feature(b.feature).is_some())
        // A renamed piece is new by name only: the body has no more pieces than it had.
        .filter(|(_, from)| now.get(from) > had.get(from))
        .map(|(b, from)| (b.name.clone(), from));
    pieces.extend(split);
    s.note_body_origins();
    let design = s.doc.clone();
    // One a feature had stored the name of is back, not new: its rule may have been taken off.
    let new: Vec<_> = pieces.iter().filter(|(piece, _)| !doc.features.iter().any(|f| f.stored_body_names().any(|n| n == piece))).cloned().collect();
    carry_plastic_rules(s, &new);
    carry_looks(s, &pieces);
    !std::sync::Arc::ptr_eq(&design, &s.doc)
}

/// The bodies `reply` says a step made out of `body` take its physical material and appearance, as
/// the pieces a cut leaves do; the pieces, each with `body`.
pub(super) fn carry_looks_to_created(s: &mut Session, reply: &Value, body: &str) -> Vec<(String, String)> {
    let pieces: Vec<(String, String)> = reply
        .get("created_bodies")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|piece| *piece != body)
        .map(|piece| (piece.to_string(), body.to_string()))
        .collect();
    carry_looks(s, &pieces);
    pieces
}

/// The physical material a piece of body `from` takes, if any: one of the body's own or of a body it
/// is a copy of, not one its frame gives it.
fn inherited_material(doc: &solidcraft_doc::Document, from: &str) -> Option<String> {
    use solidcraft_doc::MaterialSource::{Copy, Own};
    let own = matches!(doc.material_source(from), Some(Own | Copy(_)));
    // `Default` says something only where the piece would follow its frame without it. The frame may
    // be rolled back: a Break or Trim gives its pieces their material while the sketch is open.
    let says = |m: &&str| own && (*m != solidcraft_doc::DEFAULT_MATERIAL || doc.keeps_default(from));
    doc.resolved_body_material(from).filter(says).map(str::to_string)
}

/// Whether a cell of the active configuration says what the piece is made of, Default and none included.
fn configured(doc: &solidcraft_doc::Document, column: solidcraft_doc::config::Column) -> bool {
    doc.configs.active.is_some() && doc.configs.columns.contains(&column)
}

fn takes_material(doc: &solidcraft_doc::Document, piece: &str) -> bool {
    !doc.materials.contains_key(piece) && !configured(doc, solidcraft_doc::config::Column::Material(piece.to_string()))
}

fn takes_look(doc: &solidcraft_doc::Document, piece: &str) -> bool {
    !doc.appearances.bodies.contains_key(piece) && !configured(doc, solidcraft_doc::config::Column::Appearance(piece.to_string()))
}

/// Give each new piece a cut or intersect split off a body (`(piece, body)`) that body's
/// physical material and appearance, so it is still made of what the body was, and whether it adds
/// mass, its edge lines, triangle edges and collision shape, as a copy takes them (#41593). A piece
/// that already has its own (kept under its name from before) keeps it. A material a frame gives the
/// body is not copied: the piece has it from the frame too, and follows it.
pub(super) fn carry_looks(s: &mut Session, pieces: &[(String, String)]) {
    s.note_body_origins();
    let needs = |piece: &str, from: &str| {
        (takes_material(&s.doc, piece) && inherited_material(&s.doc, from).is_some())
            || (takes_look(&s.doc, piece) && s.doc.appearances.bodies.contains_key(from))
            || (s.doc.identification_body(piece).is_none() && s.doc.identification_body(from).is_some())
            || [&s.doc.massless_bodies, &s.doc.edgeless_bodies, &s.doc.triangle_edge_bodies]
                .into_iter()
                .any(|set| set.contains(from) && !set.contains(piece))
            || (!s.doc.collision_shapes.contains_key(piece) && s.doc.collision_shapes.contains_key(from))
    };
    if pieces.iter().any(|(piece, from)| needs(piece, from)) {
        give_looks(s.doc_mut(), pieces);
    }
}

/// [`carry_looks`] in `doc`, whether or not a piece needs any.
pub(super) fn give_looks(doc: &mut solidcraft_doc::Document, pieces: &[(String, String)]) {
    for (piece, from) in pieces {
        if takes_material(doc, piece)
            && let Some(material) = inherited_material(doc, from)
        {
            doc.materials.insert(piece.clone(), material);
        }
        if let Some(tint) = doc.identification_body(from) {
            doc.identification.bodies.entry(piece.clone()).or_insert(tint);
        }
        if takes_look(doc, piece)
            && let Some(look) = doc.appearances.bodies.get(from).cloned()
        {
            doc.appearances.bodies.insert(piece.clone(), look);
        }
        for set in [&mut doc.massless_bodies, &mut doc.edgeless_bodies, &mut doc.triangle_edge_bodies] {
            if set.contains(from) {
                set.insert(piece.clone());
            }
        }
        if let Some(shape) = doc.collision_shapes.get(from).copied() {
            doc.collision_shapes.entry(piece.clone()).or_insert(shape);
        }
    }
}

/// Give each new piece (`(piece, body)`) the plastic rule of its body ([`take_plastic_rule`]). While a feature is
/// redefined, a piece it made before is not new: it keeps the rule it has, or none.
fn carry_plastic_rules(s: &mut Session, pieces: &[(String, String)]) {
    let had: Vec<String> = s.redefining.and_then(|id| s.doc.feature(id)).into_iter().flat_map(|f| f.stored_body_names()).cloned().collect();
    for (piece, from) in pieces.iter().filter(|(piece, _)| !had.contains(piece)) {
        take_plastic_rule(s, piece, from);
    }
}

/// Give `to`, a copy or a piece of body `from`, the plastic rule of `from`, unless it has one of its own (#44913). It
/// gets none where a boss or another plastic feature stands on it already, as in a design made before copies took the
/// rule: the feature would get another draft. True when it was given.
pub(crate) fn take_plastic_rule(s: &mut Session, to: &str, from: &str) -> bool {
    let assigned = &s.doc.plastic.assigned;
    let Some(rule) = assigned.get(from).filter(|_| !assigned.contains_key(to)).cloned() else { return false };
    let stands = |f: &solidcraft_doc::Feature| {
        let (FeatureKind::Boss { body, position: at, .. }
        | FeatureKind::Lip { body, face: at, .. }
        | FeatureKind::SnapFit { body, position: at, .. }
        | FeatureKind::Rest { body, position: at, .. }) = &f.kind
        else {
            return false;
        };
        // One that names no body stands on the one it changed, or, while it isn't built, may on one with a face there.
        match (body, s.model.result(f.id).filter(|r| r.error.is_none() && !r.skipped)) {
            (Some(body), _) => body.0 == to,
            (None, Some(built)) => built.state.body(to).is_some_and(|now| {
                let before = s.model.state_before(f.id);
                before.body(to).is_none_or(|was| !was.body.same_shape(&now.body))
            }),
            (None, None) => s.model.state_before(f.id).body(to).is_some_and(|b| solidcraft_doc::appearance::face_index_at(b, at.0).is_some()),
        }
    };
    if s.doc.features.iter().any(stands) {
        return false;
    }
    s.doc_mut().plastic.assigned.insert(to.to_string(), rule);
    true
}

/// A Move with Copy that isn't built now (past the history marker, or suppressed) was edited from `old`: a copy that
/// is of another body now, under the name it had, has the plastic rule of that one, or none. Nothing pairs the copies
/// with their bodies once the Move is built again. The copies of a pattern or mirror of another body get new names.
pub(super) fn unbuilt_copies_take_plastic_rules(s: &mut Session, old: &solidcraft_doc::Feature) {
    if s.model.result(old.id).is_some_and(|r| r.error.is_none() && !r.skipped) {
        return;
    }
    let Some(new) = s.doc.feature(old.id) else { return };
    let bodies = |f: &solidcraft_doc::Feature| match &f.kind {
        FeatureKind::Move { copy: true, bodies, body_features, .. } if body_features.is_empty() => solidcraft_doc::plain(bodies),
        _ => Vec::new(),
    };
    let copies = old.body_names.iter().zip(&new.body_names).zip(bodies(old).into_iter().zip(bodies(new)));
    let moved: Vec<(String, String)> = copies
        .filter(|((was, name), (from, to))| was == name && !name.is_empty() && from != to)
        .map(|((_, name), (_, to))| (name.clone(), to))
        .collect();
    for (copy, source) in moved {
        match s.doc.plastic.assigned.get(&source).cloned() {
            Some(rule) => s.doc_mut().plastic.assigned.insert(copy, rule),
            None => s.doc_mut().plastic.assigned.remove(&copy),
        };
    }
}

/// The bodies whose material feature `id`, a join, took into another: those `removed` by it, and a
/// Combine's tools, which it may keep. Empty for any other feature.
fn taken_in_by_join(s: &Session, id: u64, before: &solidcraft_doc::ModelState, removed: &[String]) -> Vec<String> {
    let Some(f) = s.doc.feature(id) else { return Vec::new() };
    let tools = match &f.kind {
        FeatureKind::Combine { operation: solidcraft_doc::Operation::Join, tools, tool_features, .. } => {
            let mut all = solidcraft_doc::plain(tools);
            all.extend(tool_features.iter().flat_map(|f| before.feature_body_names(f.0)).map(str::to_string));
            all
        }
        _ if solidcraft_doc::feature_operation(f) == Some(solidcraft_doc::Operation::Join) => Vec::new(),
        _ => return Vec::new(),
    };
    removed.iter().cloned().chain(tools).collect()
}

/// A painted face stays painted on the body that now has it: a piece split off its body (`pieces`,
/// `(piece, body)`), the body itself where only the other side of the face was picked, or the body
/// a join took a painted body into (`taken_in`). Faces are matched by name with the painted ones of
/// the bodies `before` the change.
fn carry_painted_faces(s: &mut Session, before: &solidcraft_doc::ModelState, pieces: &[(String, String)], taken_in: &[String]) -> Result<()> {
    if s.doc.appearances.faces.is_empty() {
        return Ok(());
    }
    let painted_bodies: std::collections::HashSet<String> = s.doc.appearances.faces.iter().map(|f| f.body.clone()).collect();
    let state = s.model.state();
    // A piece of a face that Split Face cut is named by its own name; any other face by its name
    // without the qualifier that tells apart the parts a later step cut it into.
    let key = |name: &str| {
        if solidcraft_doc::naming::names_split_piece(name) { name.to_string() } else { solidcraft_doc::naming::strip_piece(name).to_string() }
    };
    // The faces that bound a piece, from its name: a later cut of the piece adds to them.
    let bounds = |name: &str| -> std::collections::HashSet<String> {
        name.split_once("#[").map(|(_, within)| within.trim_end_matches(']').split(',').map(str::to_string).collect()).unwrap_or_default()
    };
    let mut faces = Vec::new();
    for source in before.bodies.iter().filter(|b| painted_bodies.contains(b.definition_name())) {
        let split = pieces.iter().any(|(_, from)| *from == source.name);
        if !split && !taken_in.contains(&source.name) {
            continue;
        }
        // A name stands for a colour only where every face that has it shows that colour: two caps
        // of one extrude share a name, and painting one says nothing of the other.
        let source_names = solidcraft_doc::naming::face_names(source);
        let shown: std::collections::HashMap<usize, _> = s.doc.authored_face_colors(source).into_iter().collect();
        let mut by_name = std::collections::HashMap::new();
        let mut by_key = std::collections::HashMap::new();
        let mut parts = Vec::new();
        for (index, name) in source_names.iter().enumerate().filter(|(index, _)| solidcraft_doc::naming::face_name_exact(source, *index)) {
            let look = shown.get(&index);
            let drop_other = |held: &mut Option<&solidcraft_doc::appearance::Look>| *held = held.filter(|h| Some(*h) == look);
            by_name.entry(name.as_str()).and_modify(drop_other).or_insert(look);
            by_key.entry(key(name)).and_modify(drop_other).or_insert(look);
            parts.push((key(name), bounds(name), look));
        }
        // The colour of a face named `name`: that of the face of the same name; else of the faces
        // it is a piece of, those whose bounds it has; else of every face of its key. None where
        // they differ.
        let colour_of = |name: &str| {
            if let Some(held) = by_name.get(name) {
                return *held;
            }
            let (face, within) = (key(name), bounds(name));
            let mut of = parts.iter().filter(|(k, b, _)| *k == face && b.is_subset(&within)).map(|(_, _, look)| *look);
            match of.next() {
                Some(first) => first.filter(|look| of.all(|other| other == Some(*look))),
                None => by_key.get(&face).copied().flatten(),
            }
        };
        let on = |body: &solidcraft_doc::ModelBody, at: Vec3| {
            solidcraft_doc::appearance::face_index_at(body, solidcraft_doc::apply_point(&body.source_transform, at))
        };
        // The faces picked on this body, each with its name: the point tells which face was meant
        // where two share one.
        let picked: Vec<_> = s
            .doc
            .appearances
            .faces
            .iter()
            .filter(|f| f.body == source.definition_name() && !f.strict_name)
            .filter_map(|f| source_names.get(on(source, f.point)?).map(|name| (f.clone(), key(name))))
            .collect();
        // A pick whose point went to a piece stays on this body too, so that suppressing, deleting
        // or rolling back the split gives the colour back. Where its name would now colour a face
        // here that did not show that colour, it goes with the piece.
        if let Some(left) = state.body(&source.name).filter(|_| split) {
            let gone: Vec<_> = picked
                .iter()
                .map(|(f, _)| f)
                .filter(|f| on(left, f.point).is_none())
                .filter(|f| state.bodies.iter().any(|b| pieces.iter().any(|(piece, _)| *piece == b.name) && on(b, f.point).is_some()))
                .collect();
            if !gone.is_empty() {
                let left_names = solidcraft_doc::naming::face_names(left);
                let harmful: Vec<_> = s
                    .doc
                    .appearances
                    .faces
                    .iter()
                    .zip(s.doc.face_look_pieces(left))
                    .filter(|(f, shown)| {
                        gone.contains(f) && shown.iter().any(|(index, _)| left_names.get(*index).and_then(|name| colour_of(name)) != Some(&f.look))
                    })
                    .map(|(f, _)| f.clone())
                    .collect();
                if !harmful.is_empty() {
                    s.doc_mut().appearances.faces.retain(|f| !harmful.contains(f));
                }
            }
        }
        let targets = state.bodies.iter().filter(|b| {
            if split {
                b.name == source.name || pieces.iter().any(|(piece, from)| *from == source.name && *piece == b.name)
            } else {
                b.name != source.name && before.body(&b.name).is_none_or(|old| !old.body.same(&b.body))
            }
        });
        for target in targets {
            let mut painted: std::collections::HashSet<usize> = s.doc.authored_face_colors(target).into_iter().map(|(index, _)| index).collect();
            let target_names = solidcraft_doc::naming::face_names(target);
            for (f, held) in picked.iter().filter(|_| target.name != source.name) {
                let Some(index) = on(target, f.point) else { continue };
                if target_names.get(index).is_some_and(|name| key(name) == *held) && painted.insert(index) {
                    faces.push(solidcraft_doc::appearance::FaceLook { body: target.definition_name().to_string(), ..f.clone() });
                }
            }
            for (index, name) in target_names.iter().enumerate() {
                let Some(look) = colour_of(name) else {
                    continue;
                };
                if painted.contains(&index) || !solidcraft_doc::naming::face_name_exact(target, index) {
                    continue;
                }
                if s.doc.appearances.faces.len().saturating_add(faces.len()) >= 100_000 {
                    return Err(EngineError::Other("too many face appearances".into()));
                }
                let Some(point) = face_look_point(&target.body, index)? else { continue };
                faces.push(solidcraft_doc::appearance::FaceLook {
                    body: target.definition_name().to_string(),
                    point,
                    look: look.clone(),
                    name: Some(name.clone()),
                    strict_name: false,
                    certificate: None,
                });
            }
        }
    }
    if !faces.is_empty() {
        s.doc_mut().appearances.faces.extend(faces);
    }
    Ok(())
}

/// Give each body a pasted feature made (`(body, original)`) what the original has in `from`: its
/// physical material, body appearance, what `body.mass` says of it, edge lines and collision shape
/// (#41598). The two are independent, so unlike a pattern's copy it does not follow the original.
pub(super) fn pasted_bodies_keep_looks(s: &mut Session, from: &solidcraft_doc::Document, pasted: &[(String, String)]) {
    let state = s.model.state();
    let pasted: Vec<_> = pasted.iter().filter(|(body, _)| state.body(body).is_some()).collect();
    if pasted.is_empty() {
        return;
    }
    let doc = s.doc_mut();
    for (body, original) in pasted {
        // A pasted Pattern's or Mirror's copy has these from the body it is a copy of, unless the
        // original has others of its own, or none.
        let material = from.resolved_body_material(original).unwrap_or(solidcraft_doc::DEFAULT_MATERIAL);
        // A body of a pasted frame or connector follows that step, which has the material it was
        // copied with, unless the original has one of its own or of a body it is a copy of.
        let own = matches!(from.material_source(original), Some(solidcraft_doc::MaterialSource::Own | solidcraft_doc::MaterialSource::Copy(_)));
        if (own || !doc.body_origins.contains_key(body)) && doc.resolved_body_material(body).unwrap_or(solidcraft_doc::DEFAULT_MATERIAL) != material {
            doc.materials.insert(body.clone(), material.to_string());
        }
        match from.appearances.bodies.get(original) {
            Some(look) => doc.appearances.bodies.insert(body.clone(), look.clone()),
            None => doc.appearances.bodies.remove(body),
        };
        match from.identification_body(original) {
            Some(tint) => doc.identification.bodies.insert(body.clone(), tint),
            None => doc.identification.bodies.remove(body),
        };
        doc.set_mass_choice(body, from.mass_choice(original));
        if from.edgeless_bodies.contains(original) {
            doc.edgeless_bodies.insert(body.clone());
        }
        if from.triangle_edge_bodies.contains(original) {
            doc.triangle_edge_bodies.insert(body.clone());
        }
        if let Some(shape) = from.collision_shapes.get(original) {
            doc.collision_shapes.insert(body.clone(), *shape);
        }
        // The rule goes by its name: a design without one of that name keeps its active rule.
        if let Some(rule) = from.plastic.assigned.get(original).filter(|rule| doc.plastic_rule(rule).is_some()) {
            doc.plastic.assigned.insert(body.clone(), rule.clone());
        }
    }
}

fn extrude(s: &mut Session, p: &Value) -> Result<Value> {
    super::extrude_component::construct(s, p, "solid.extrude", extrude_profiles)
}

/// The extrusions `p` asks for, in the active component.
fn extrude_profiles(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.extrude";
    let grouped = if let Some(value) = p.get("faces") {
        if p.get("face").is_some() || p.get("sketch").is_some() || p.get("profiles").is_some() {
            return Err(bad(cmd, "faces cannot be combined with face, sketch or profiles"));
        }
        let faces = value
            .as_array()
            .filter(|faces| !faces.is_empty() && faces.len() <= 1024)
            .ok_or_else(|| bad(cmd, "faces must contain between 1 and 1024 points"))?;
        let points = faces.iter().map(|point| vec3(point).ok_or_else(|| bad(cmd, "faces must be points [x,y,z]"))).collect::<Result<Vec<_>>>()?;
        let fixed = fixed_param(p, cmd)?;
        let groups = super::face::face_groups(s, &points, cmd, str_(p, "face_body"))?;
        // Faces in different planes extrude each by itself. Every face's profile is taken from
        // the body as picked, before the first extrusion grows it (#11492).
        if groups.len() > 1 {
            let mut profiles = Vec::new();
            for group in &groups {
                let (id, points, body) = super::face::sketch_of_faces(s, group, cmd, str_(p, "face_body"), fixed)?;
                profiles.push((id, Some(ProfileSel::Points { points }), Some(body)));
            }
            let mut reply = Value::Null;
            for profile in profiles {
                reply = extrude_from(s, p, Some(profile))?;
            }
            return Ok(reply);
        }
        let (id, points, body) = super::face::sketch_of_faces(s, &points, cmd, str_(p, "face_body"), fixed)?;
        Some((id, Some(ProfileSel::Points { points }), Some(body)))
    } else {
        // A face is the whole profile: a sketch or profiles beside it would be dropped unseen.
        if p.get("face").is_some_and(|v| !v.is_null()) && (p.get("sketch").is_some_and(|v| !v.is_null()) || p.get("profiles").is_some()) {
            return Err(bad(cmd, "an extrude's profile is either a face or a sketch, not both"));
        }
        None
    };
    extrude_from(s, p, grouped)
}

fn extrude_from(s: &mut Session, p: &Value, grouped: Option<FaceProfile>) -> Result<Value> {
    let cmd = "solid.extrude";
    // A planar body face extrudes like a profile: its boundary is copied into a sketch on it.
    let (sketch, face_profile, face_body) = if let Some(grouped) = grouped {
        grouped
    } else {
        match p.get("face") {
            Some(value) => {
                let fp = vec3(value).ok_or_else(|| bad(cmd, "`face` must be a point [x, y, z]"))?;
                let (id, inside, body) = super::face::sketch_of_face(s, fp, cmd, str_(p, "face_body"), fixed_param(p, cmd)?)?;
                (id, Some(ProfileSel::Points { points: vec![inside] }), Some(body))
            }
            None => (feature_sketch(s, p, cmd)?, None, None),
        }
    };
    let mut extent = extent_param(s, p, cmd)?;
    extent.to_next = to_next_param(p, cmd)?;
    if extent.profile_offset.is_some() && bool_(p, "thin") == Some(true) {
        return Err(bad(cmd, THIN_PROFILE_OFFSET));
    }
    // A thin extrude of `profiles` walls their outline (#29484); one of `curves`, the curves.
    let mut outline = None;
    let thin = match bool_(p, "thin") {
        Some(true) => {
            if face_profile.is_some() {
                return Err(bad(cmd, "a thin extrude follows `curves` or the outline of `profiles`; it takes no `face`"));
            }
            outline = thin_outline(s, p, sketch, cmd)?;
            Some(thin_param(s, p, sketch, cmd, outline.as_ref())?)
        }
        _ if p.get("thin").is_some_and(|v| !v.is_boolean()) => return Err(bad(cmd, "`thin` must be true or false")),
        _ => None,
    };
    let target_features = feature_body_refs(s, p, "target_features", cmd)?;
    let auto = str_(p, "operation").is_some_and(|o| o.eq_ignore_ascii_case("auto"));
    let named = !string_list(cmd, p, "targets")?.is_empty() || !target_features.is_empty() || !string_list(cmd, p, "participants")?.is_empty();
    // Auto leaves the hidden body the sketch is on alone, as its probe does.
    let auto_hidden = if auto && face_body.is_none() && !named { hidden_face_body(s, sketch) } else { None };
    let operation = if auto {
        match Operation::parse(auto_operation_in(s, p, &s.model.state(), s.active_component).unwrap_or("new")).unwrap_or(Operation::NewBody) {
            Operation::Join if auto_hidden.is_some() => Operation::NewBody,
            o => o,
        }
    } else {
        operation(p, cmd)?
    };
    // A Join To Object joins the bodies it runs to only as its targets, where the dialog shows
    // them and they can be taken out (#6424, #18428). Either side can run to one: `to`, or the
    // second side's `to2` (#24929). `to_body_apart: false` is not a choice for new work: it is
    // the value designs saved before this keep, where those bodies joined whatever the targets
    // said, and a redefine of one of them may pass it along.
    let to_object = extent.to.is_some() || extent.to2.is_some();
    if operation == Operation::Join && to_object {
        extent.to_body_apart = match p.get("to_body_apart") {
            None => true,
            Some(Value::Bool(apart)) => *apart,
            Some(_) => return Err(bad(cmd, "`to_body_apart` must be true or false")),
        };
    }
    let mut targets = string_list(cmd, p, "targets")?;
    let all_touched = all_bodies_touched(p, cmd)?;
    // Only a Join takes the bodies it runs to, so only a Join can keep them apart (#19671).
    if extent.to_body_apart && (operation != Operation::Join || !to_object) {
        return Err(bad(cmd, "`to_body_apart: true` needs a Join that runs to an object (`to` or `to2`)"));
    }
    let mut p = std::borrow::Cow::Borrowed(p);
    if operation == Operation::Join
        && targets.is_empty()
        && target_features.is_empty()
        && !all_touched
        && string_list(cmd, &p, "participants")?.is_empty()
    {
        // A face's outward extension joins that body, and so does a profile sketched on a body's
        // face. Assembly neighbours can touch only an edge of the tool: trying to join them
        // first fails, or absorbs unrelated parts (#226). A profile drawn past the face can lie
        // on a neighbour's face too: a rib on a bracket's side welded in the motor the bracket
        // holds, a join that ran for minutes and failed (#1349).
        // Store the resolved target so recomputes and reopening keep the same scope.
        targets.extend(match face_body {
            Some(body) => Some(body),
            None => shown_face_body(s, sketch, cmd)?,
        });
        // To Object, the bodies it runs to join too (#6424). With no face's body, the automatic
        // scope already joins every body the tool meets, those among them.
        if extent.to_body_apart && !targets.is_empty() {
            for body in to_object_targets(s, sketch, &extent) {
                if !targets.contains(&body) {
                    targets.push(body);
                }
            }
        }
    } else if let Some(hidden) = auto_hidden.filter(|_| operation == Operation::Cut && !all_touched) {
        // All (`all_bodies_touched`) takes hidden bodies too: only the probe goes by the shown ones.
        let st = s.model.state();
        let shown = shown_targets(s, active_scope(s, &st), operation);
        if shown.is_empty() {
            return Err(bad(
                cmd,
                format!("no visible body to cut: `{hidden}`, the body this sketch is on, is hidden; show it, or choose participants"),
            ));
        }
        p.to_mut()["participants"] = json!(shown);
    } else if target_features.is_empty()
        && let Some(parts) = cut_scope(s, &p, operation, sketch, face_body, cmd)?
    {
        p.to_mut()["participants"] = json!(parts);
    }
    let profiles = match face_profile {
        Some(f) => f,
        None if thin.is_some() => outline.unwrap_or(ProfileSel::All),
        None => profiles_or_default(s, &p, sketch, cmd)?,
    };
    let kind = FeatureKind::Extrude {
        sketch: SketchId(sketch),
        profiles,
        extent,
        operation,
        targets: targets.into_iter().map(BodyName).collect(),
        target_features,
        thin,
    };
    let mut reply = add_feature(s, &p, kind)?;
    append_extrude_advice(s, &p, &mut reply);
    Ok(reply)
}

/// A profile choice is advice for this call, separate from any warning on the evaluated
/// feature. Both creation and redefinition report it alongside that warning.
pub(super) fn append_extrude_advice(s: &Session, params: &Value, reply: &mut Value) {
    let Some(feature) = reply.get("feature").and_then(Value::as_u64).and_then(|id| s.doc.feature(id)) else { return };
    append_shared_point_advice(s, params, feature, reply);
    // Advice about the profile choice is for a call that made none; the flat-profile warning below
    // is about what is extruded, so it also follows an explicit choice, and looks at the picked profiles only.
    let chose_profiles = params.get("profiles").is_some();
    if !chose_profiles
        && let FeatureKind::Extrude { sketch, profiles: ProfileSel::All, operation: Operation::Join, thin: None, .. } = &feature.kind
        && s.model.state().sketch(sketch.0).is_some_and(has_projected_rim)
    {
        append_reply_warning(
            reply,
            "Join filled the area inside the offset. The projected outline is reference geometry. \
             To join the rim instead, set `profiles` to `[{\"point\":[x,y]}]` with a point between the two loops.",
        );
    }
    // A profile with next to no area (a triangle whose sides are 40, 70 and 30 lies flat) builds
    // as a sliver the solver's tolerance leaves, with nothing to say so (#34691).
    if let FeatureKind::Extrude { sketch, profiles, thin: None, .. } = &feature.kind
        && s.model.state().sketch(sketch.0).is_some_and(|ss| {
            solidcraft_doc::profile_selection_indices(ss, profiles)
                .is_ok_and(|picked| picked.iter().any(|&i| ss.profiles.get(i).is_some_and(is_flat_profile)))
        })
    {
        append_reply_warning(
            reply,
            "A profile of the sketch has next to no area (its sides lie almost on a line), so the extrude makes only a sliver of it. \
             Check the sketch's dimensions: the two shorter sides of a triangle must add up to more than the longest side.",
        );
    }
}

/// A To / From Object point of this call on faces of two bodies takes one of them; say which
/// (#40867), as a face pick on two touching parts does (#12385).
fn append_shared_point_advice(s: &Session, params: &Value, feature: &solidcraft_doc::Feature, reply: &mut Value) {
    use solidcraft_doc::ObjectPick;
    let picks = [("to", ObjectPick::To), ("from", ObjectPick::From), ("to2", ObjectPick::SecondTo)];
    let given: Vec<_> = picks.into_iter().filter_map(|(key, pick)| Some((key, pick, params.get(key).and_then(vec3)?))).collect();
    if given.is_empty() {
        return;
    }
    let st = s.model.state_before(feature.id);
    for (key, pick, point) in given {
        if let Some((taken, held)) = solidcraft_doc::object_point_bodies(&s.doc, &st, feature, pick) {
            append_reply_warning(reply, &super::face::shared_point_note(key, point, &held, &taken));
        }
    }
}

/// The most a flat profile's area squared may be, as a part of its outline's length cubed (mm).
/// Sides that lie on a line to within the solver's tolerance leave a sliver whose width goes with
/// the square root of its length, so its area squared goes with the length cubed: this catches
/// flat triangles from 2 to 1400 mm long with a margin of 5 or more, and not a strip of 1000 by
/// 0.01 mm.
const FLAT_PROFILE_LIMIT: f64 = 1.2e-10;

/// Whether `p` is flat: its sides lie on a line but for what the solver's tolerance leaves
/// ([`FLAT_PROFILE_LIMIT`]).
fn is_flat_profile(p: &solidcraft_sketch::Profile) -> bool {
    let outline: f64 = p.region.outer.segs.iter().map(cad_values::Seg2::length).sum();
    outline.is_finite() && outline > 0.0 && p.area * p.area <= FLAT_PROFILE_LIMIT * outline * outline * outline
}

/// A projected outline and its inward offset (#32645). The solved profiles must show just the
/// rim and its centre. A separate projection, an outward offset or a pad drawn on a face does
/// not imply a rim.
fn has_projected_rim(ss: &solidcraft_doc::SolvedSketch) -> bool {
    let sk = &ss.sketch;
    if sk.offsets.is_empty() || sk.links.is_empty() || ss.profiles.len() != 2 {
        return false;
    }
    let Some(rim) = ss.profiles.iter().find(|p| !p.hole_curves.is_empty()) else { return false };
    let Some((outer, holes)) = rim.whole_curve_boundaries() else { return false };
    let [inner] = holes.as_slice() else { return false };
    // Whole boundaries list each curve once, sorted by id.
    let links: std::collections::HashSet<_> = sk.links.iter().filter(|l| l.kind == solidcraft_sketch::LinkKind::Project).map(|l| &l.id).collect();
    let projected = sk.curves.iter().filter(|c| c.link.as_ref().is_some_and(|id| links.contains(id)));
    projected.filter(|c| outer.binary_search(&c.id).is_ok()).count() == outer.len()
        && sk.offsets.iter().any(|offset| {
            offset.closed
                && offset.sources.len() == outer.len()
                && offset.outputs.len() == inner.len()
                && offset.sources.iter().all(|(id, _)| outer.binary_search(id).is_ok())
                && offset.outputs.iter().all(|id| inner.binary_search(id).is_ok())
        })
}

/// The bodies an extrude To Object from `sketch` runs to ([`solidcraft_doc::to_object_body`]),
/// as a Join's default targets: the first side's, then the second side's (Two Sides), each when
/// it is one of the active component's shown solid bodies, once. `extent` is in world
/// coordinates, as the command took it.
pub(crate) fn to_object_targets(s: &Session, sketch: u64, extent: &Extent) -> Vec<String> {
    if extent.to.is_none() && extent.to2.is_none() {
        return Vec::new();
    }
    // The picks are put in the active component's frame as the feature will keep them.
    let mut kind = FeatureKind::Extrude {
        sketch: SketchId(sketch),
        profiles: ProfileSel::All,
        extent: extent.clone(),
        operation: Operation::Join,
        targets: Vec::new(),
        target_features: Vec::new(),
        thin: None,
    };
    super::component::to_active_frame(s, &mut kind);
    let FeatureKind::Extrude { extent, .. } = &kind else { return Vec::new() };
    let st = s.model.state();
    let mut out: Vec<String> = Vec::new();
    for second in [false, true] {
        if let Some(name) = solidcraft_doc::to_object_body(&s.doc, &st, s.active_component, sketch, extent, &[], second)
            && joinable_in(s, &st, &name)
            && !out.contains(&name)
        {
            out.push(name);
        }
    }
    out
}

/// Whether `name` can be a Join's default target: one of the active component's shown solid
/// bodies. A hidden body is left alone (#2464), a surface is no solid to join.
pub fn joinable_body(s: &Session, name: &str) -> bool {
    joinable_in(s, &s.model.state(), name)
}

/// [`joinable_body`] among the bodies of `st`.
fn joinable_in(s: &Session, st: &solidcraft_doc::ModelState, name: &str) -> bool {
    solid_in(s, st, name) && s.body_visible(name)
}

/// Whether `name` is one of the active component's solid bodies in `st`, shown or not.
fn solid_in(s: &Session, st: &solidcraft_doc::ModelState, name: &str) -> bool {
    active_scope(s, st).into_iter().any(|b| b.name == name && !b.is_surface())
}

/// The body one side of the extrude `feature` runs To Object to (the second side's when
/// `second`), as its evaluation finds it in the model before it, when that body could be a
/// Join's default target ([`joinable_body`]). An older Join To Object (`to_body_apart` unset)
/// joins that body whatever its targets say, hidden or not: a hidden one is named too, so its
/// edit keeps joining it.
pub fn feature_to_object_target(s: &Session, feature: u64, second: bool) -> Option<String> {
    let f = s.doc.feature(feature)?;
    let FeatureKind::Extrude { sketch, extent, .. } = &f.kind else { return None };
    let st = s.model.state_before(feature);
    let name = solidcraft_doc::to_object_body(&s.doc, &st, f.component, sketch.0, extent, &f.face_names, second)?;
    let joined = if extent.to_body_apart { joinable_in(s, &st, &name) } else { solid_in(s, &st, &name) };
    joined.then_some(name)
}

/// The target a Join from a profile of `sketch` takes when it names none: the body whose face
/// the sketch is on ([`face_body_reached`]), else none (the automatic scope).
pub fn sketch_join_target(s: &Session, sketch: u64) -> Option<String> {
    face_body_reached(s, sketch).ok().flatten()
}

/// What a cut or intersect from a profile on a body's face takes part in when it names no
/// bodies and that body is in a component inside the active one (#5679): every body of that
/// body's part, as a part scope ([`solidcraft_doc::PART_SCOPE`]) the evaluator reads as the
/// part's bodies at each rebuild. All stays inside the part the sketch is on: the active
/// component's own bodies and the other parts are left alone, and a body added to the part
/// later is cut too (T-6296). `None` when the body is one of the active component's own, whose
/// bodies a cut that names none already takes, or the sketch is on no body's face: a component
/// with no body of its own then cuts every body (#1234).
fn cut_scope(s: &Session, p: &Value, operation: Operation, sketch: u64, face_body: Option<String>, cmd: &str) -> Result<Option<Vec<String>>> {
    if !matches!(operation, Operation::Cut | Operation::Intersect)
        || !string_list(cmd, p, "targets")?.is_empty()
        || !string_list(cmd, p, "participants")?.is_empty()
    {
        return Ok(None);
    }
    let Some(body) = face_body_reached(s, sketch)?.or(face_body) else { return Ok(None) };
    let st = s.model.state();
    let Some(component) = st.body(&body).map(|b| s.doc.model_body_component(b)) else { return Ok(None) };
    if component == s.active_component || !s.doc.component_within(component, s.active_component) {
        return Ok(None);
    }
    Ok(Some(solidcraft_doc::part_scope_participants(component)))
}

/// The curve ids of one `profiles` entry: `[ids]`, `{curves: [...]}` or the outer loop of
/// `{loops: [...]}`. An entry naming none is refused.
fn curve_entry_ids(cmd: &str, x: &Value) -> Result<Vec<String>> {
    let ids: Vec<String> = match x {
        Value::Array(ids) => ids.iter().filter_map(|i| i.as_str().map(str::to_string)).collect(),
        Value::Object(_) => {
            if x.get("curves").is_some() {
                string_list(cmd, x, "curves")?
            } else if let Some(ls) = x.get("loops").and_then(Value::as_array) {
                let outer = ls.iter().find(|l| l.get("outer").and_then(Value::as_bool).unwrap_or(true)).or(ls.first());
                match outer {
                    Some(l) => string_list(cmd, l, "curves")?,
                    None => Vec::new(),
                }
            } else {
                Vec::new()
            }
        }
        _ => Vec::new(),
    };
    if ids.is_empty() {
        return Err(bad(cmd, "each profile must be an index, a list of curve ids, {curves}, {loops} or {point}"));
    }
    Ok(ids)
}

/// One entry of a `profiles` list that mixes forms.
pub(crate) enum MixedPick {
    Index(usize),
    Point(solidcraft_kernel::api::record::Vec2),
    Curves(Vec<String>),
}

/// Whether one entry of a `profiles` list is a curve pick as [`profiles`] reads a curve list: a
/// list of ids, or an object with `curves` or `loops` (either wins over a `point` beside it).
fn is_curve_entry(x: &Value) -> bool {
    x.is_array() || x.get("curves").is_some() || x.get("loops").is_some()
}

/// The entries of a `profiles` list that mixes forms (index, `{point}` and curve picks), in order;
/// `None` for any other value, which [`profiles`] reads (a list of one form, and a curve list
/// whose entries also carry a `point`, read as before).
pub(crate) fn mixed_picks(v: &Value, cmd: &str) -> Result<Option<Vec<MixedPick>>> {
    let Value::Array(a) = v else { return Ok(None) };
    if a.is_empty() || a.len() > 10_000 || a.iter().all(Value::is_u64) || a.iter().all(|x| x.get("point").is_some()) {
        return Ok(None);
    }
    if !a.iter().any(|x| x.is_u64() || (x.get("point").is_some() && !is_curve_entry(x))) {
        return Ok(None);
    }
    let mut picks = Vec::with_capacity(a.len());
    for x in a {
        picks.push(if let Some(i) = x.as_u64() {
            MixedPick::Index(usize::try_from(i).map_err(|_| bad(cmd, format!("there is no profile {i}")))?)
        } else if is_curve_entry(x) || x.get("point").is_none() {
            MixedPick::Curves(curve_entry_ids(cmd, x)?)
        } else {
            MixedPick::Point(x.get("point").and_then(vec2).ok_or_else(|| bad(cmd, "profile point must be [x, y]"))?)
        });
    }
    Ok(Some(picks))
}

/// A mixed `profiles` list checked against the sketch as now solved: an index must exist, a point
/// lie in a region, a curve pick bound exactly one region, and no region may be named twice (as a
/// list of indices or of points refuses it). Each entry stays a selection of its own form
/// ([`ProfileSel::Mixed`]), which [`stable_profiles`] keeps as that form is kept alone in a list.
fn resolve_mixed_picks(s: &Session, sketch: u64, picks: Vec<MixedPick>, cmd: &str) -> Result<ProfileSel> {
    use solidcraft_doc::sketch::profile_at_point;
    let st = s.model.state();
    let ss = st.sketch(sketch).ok_or_else(|| bad(cmd, "the sketch's profiles are not known yet (is it past the history marker?)"))?;
    // Offset roles are named by their offset and keep their repeats, as `stable_profiles` reads them.
    let reserved: std::collections::BTreeSet<&str> = ss
        .sketch
        .offsets
        .iter()
        .filter_map(|offset| offset.topology.as_ref())
        .flat_map(|topology| topology.roles.iter().map(|role| role.output.as_str()))
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    let mut kept = Vec::with_capacity(picks.len());
    for pick in picks {
        let (index, entry) = match pick {
            MixedPick::Index(i) => {
                if i >= ss.profiles.len() {
                    return Err(bad(cmd, format!("there is no profile {i} in {} (it has {})", ss.name, ss.profiles.len())));
                }
                (i, ProfileSel::Indices { indices: vec![i] })
            }
            MixedPick::Point(q) => {
                let i = profile_at_point(&ss.profiles, q)
                    .ok_or_else(|| bad(cmd, format!("no profile of {} contains the point [{}, {}]", ss.name, q.x, q.y)))?;
                (i, ProfileSel::Points { points: vec![q] })
            }
            MixedPick::Curves(mut ids) => {
                if !ids.iter().any(|id| reserved.contains(id.as_str())) {
                    let mut once = std::collections::BTreeSet::new();
                    ids.retain(|id| once.insert(id.clone()));
                }
                let found = solidcraft_doc::profile_selection_indices(
                    ss,
                    &ProfileSel::Curves { loops: vec![ids.clone()], sides: Vec::new(), holes: Vec::new(), beside: Vec::new() },
                )
                .map_err(|e| bad(cmd, e.to_string()))?;
                match found.as_slice() {
                    [one] => {
                        let holes = solidcraft_doc::picked_holes(ss, &[*one]);
                        (*one, ProfileSel::Curves { loops: vec![ids], sides: Vec::new(), holes, beside: Vec::new() })
                    }
                    _ => return Err(bad(cmd, format!("the curves {} do not bound one profile of {}", ids.join(", "), ss.name))),
                }
            }
        };
        if !seen.insert(index) {
            return Err(bad(cmd, format!("two picks name the same profile ({index}) of {}", ss.name)));
        }
        kept.push(entry);
    }
    Ok(ProfileSel::Mixed { picks: kept })
}

/// A feature's `profiles` as given, read with its sketch: a list that mixes forms
/// ([`mixed_picks`]) becomes a [`ProfileSel::Mixed`] of its entries; anything else is read by
/// [`profiles`], as before.
pub(crate) fn sketch_profiles(s: &Session, p: &Value, sketch: u64, cmd: &str) -> Result<ProfileSel> {
    profiles(p, cmd).or_else(|e| match p.get("profiles").map(|v| mixed_picks(v, cmd)).transpose()?.flatten() {
        Some(picks) => resolve_mixed_picks(s, sketch, picks, cmd),
        None => Err(e),
    })
}

/// A solid feature's `profiles`: as given, or, when omitted, what an extrude takes (#14395).
fn profiles_or_default(s: &Session, p: &Value, sketch: u64, cmd: &str) -> Result<ProfileSel> {
    if p.get("profiles").is_none() { Ok(default_extrude_profiles(s, sketch)) } else { sketch_profiles(s, p, sketch, cmd) }
}

/// The profiles an extrude takes when `profiles` is omitted
/// ([`solidcraft_doc::default_profile_selection`]): `All` where that is every drawn profile,
/// otherwise [`ProfileSel::DrawnMaterialFilled`], which the feature works out again from the sketch on
/// every evaluation, so it follows an outline drawn again with new curves (#33362).
pub(super) fn default_extrude_profiles(s: &Session, sketch: u64) -> ProfileSel {
    let st = s.model.state();
    let Some(ss) = st.sketch(sketch) else { return ProfileSel::All };
    let mut saved = solidcraft_doc::default_profile_selection(ss);
    if matches!(saved, ProfileSel::All) {
        return ProfileSel::All;
    }
    // A pick that would be saved by the curves around its profiles (their ids, or whole
    // boundaries where a loop repeats a curve, as a closed ellipse's spans do) is worked out again
    // instead. The whole faces a projection outlines (`linked_faces`) keep that form: they keep
    // the face's name on a join or cut and follow the face's new edges. A pick that can't be
    // captured stays as it was, and the command refuses it as before.
    let picked = saved.clone();
    match stable_one(s, sketch, ss, &mut saved, false) {
        Ok(()) if matches!(saved, ProfileSel::LinkedFaces { .. }) => saved,
        Ok(()) => ProfileSel::DrawnMaterialFilled,
        Err(_) => picked,
    }
}

/// The matrix taking a point of the active component's frame into the frame `b`'s geometry is
/// kept in, as the evaluator moves a tool into it; `None` when the two are the same.
fn into_body_frame(s: &Session, b: &solidcraft_doc::ModelBody) -> Option<solidcraft_doc::Mat> {
    let frame = s.doc.component_transform(s.doc.model_body_component(b));
    let world = s.doc.model_body_offset(b).map_or(frame, |offset| solidcraft_doc::mat_mul(&frame, offset));
    let active = s.doc.component_transform(s.active_component);
    if world == active {
        return None;
    }
    solidcraft_doc::mat_inverse(&world).map(|into| solidcraft_doc::mat_mul(&into, &active))
}

/// The body whose face `sketch` is attached to, when a join or cut made in the active component
/// can change it: one of the active component's own ([`active_scope`]), or one in a component
/// inside it, moved or turned, which is changed in its own component, so every placement of that
/// component shows the change (#5679). `Ok(None)` when the sketch is not on a face, or the body is
/// outside the active component. Refused where the change can't be made in the body's component:
/// its bodies come from a linked design file, or the face was picked on a further placement of a
/// component placed more than once (the change is drawn at the first).
fn face_body_reached(s: &Session, sketch: u64) -> Result<Option<String>> {
    let Some(FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Face { anchor: Some(anchor), .. }, .. }) = s.doc.feature(sketch).map(|f| &f.kind)
    else {
        return Ok(None);
    };
    let st = s.model.state();
    if let Some(own) = active_scope(s, &st).into_iter().find(|b| b.name == anchor.target.body) {
        return Ok(Some(own.name.clone()));
    }
    let Some(body) = st.body(&anchor.target.body) else { return Ok(None) };
    let component = s.doc.model_body_component(body);
    if !s.doc.component_within(component, s.active_component) {
        return Ok(None);
    }
    body_reachable(s, &body.name, &anchor.path)?;
    Ok(Some(body.name.clone()))
}

/// Refuses a join or cut into `body_name` that can't be made in its component: its bodies come
/// from a linked design file, or `path` (the placement picked; empty for none) is not the first
/// placement of a component placed more than once.
fn body_reachable(s: &Session, body_name: &str, path: &[u64]) -> Result<()> {
    let st = s.model.state();
    let Some(body) = st.body(body_name) else { return Ok(()) };
    let component = s.doc.model_body_component(body);
    let name = |c: u64| s.doc.components.iter().find(|x| x.id == c).map_or_else(|| format!("component {c}"), |x| x.name.clone());
    let mut c = component;
    for _ in 0..1000 {
        if c == s.active_component || c == 0 {
            break;
        }
        // STEP links remain editable import bases: downstream features rebuild when their
        // source updates. Linked designs keep their own editable history in the source file.
        if s.doc.links.get(&c).is_some_and(|link| link.is_design()) {
            return Err(EngineError::Other(format!(
                "`{}` is in {}, which is linked to a design file: open that design to change it, or break the link first",
                body.name,
                name(c)
            )));
        }
        match s.doc.components.iter().find(|x| x.id == c) {
            Some(x) => c = x.parent,
            None => break,
        }
    }
    if !path.is_empty() && path != s.doc.first_path(component) {
        return Err(EngineError::Other(format!(
            "`{}` is in {}, which is placed more than once, and the sketch is on another placement than the first: activate that placement of {} to cut or join it there",
            body.name,
            name(component),
            name(component)
        )));
    }
    Ok(())
}

/// A hole's face points, named on the bodies it drills where one of theirs holds the point
/// (#7520): a face of another body in the same plane, a hidden one the hole leaves alone, would
/// otherwise take the name of the face that was picked. Over every body, as before, elsewhere.
fn hole_face_names(s: &Session, p: &Value, kind: &FeatureKind) -> Result<Vec<String>> {
    if matches!(kind, FeatureKind::Hole { from_position: true, .. } | FeatureKind::Hole { position_in_component: true, .. }) {
        return Ok(Vec::new());
    }
    let st = s.model.state();
    let all = solidcraft_doc::face_point_names(&s.doc, &st, kind, s.active_component)?;
    let drilled = string_list_or_default(p, "participants");
    if drilled.is_empty() || drilled.iter().any(|b| b == "*") {
        return Ok(all);
    }
    let mut scoped = solidcraft_doc::ModelState::default();
    scoped.bodies = st.bodies.only(|b| drilled.contains(&b.name));
    let own = solidcraft_doc::face_point_names(&s.doc, &scoped, kind, s.active_component)?;
    Ok(own.into_iter().zip(all).map(|(own, any)| if own.is_empty() { any } else { own }).collect())
}

/// The body whose face `sketch` is attached to (on the face itself, not offset from it), when
/// it is one the active component works on ([`active_scope`]).
fn sketch_face_body(s: &Session, sketch: u64) -> Option<String> {
    let FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Face { anchor: Some(anchor), .. }, .. } = &s.doc.feature(sketch)?.kind else {
        return None;
    };
    let st = s.model.state();
    active_scope(s, &st).into_iter().find(|b| b.name == anchor.target.body).map(|b| b.name.clone())
}

/// The body `sketch` is on when it or its placement is hidden.
fn hidden_face_body(s: &Session, sketch: u64) -> Option<String> {
    face_body_reached(s, sketch).ok().flatten().filter(|b| !s.body_visible(b))
}

/// [`face_body_reached`] as a Join's default target, refused when that body or its placement is
/// hidden: a hidden body is left alone (#1988, #14476).
fn shown_face_body(s: &Session, sketch: u64, cmd: &str) -> Result<Option<String>> {
    match face_body_reached(s, sketch)? {
        Some(body) if !s.body_visible(&body) => Err(bad(
            cmd,
            format!("no visible body to join: `{body}`, the body this sketch is on, is hidden; show it, choose explicit targets, or use New Body"),
        )),
        reached => Ok(reached),
    }
}

/// The bodies a Join named none for: the body whose face a profile sketch is on (the first
/// sketch that is on one), as for an extrude, also in a component inside the active one, moved
/// or turned (#5679; refused as [`shown_face_body`] says). Explicit `targets` or
/// `participants` keep theirs, and `all_bodies_touched` takes no default.
fn face_join_targets(s: &Session, p: &Value, operation: Operation, sketches: &[u64], cmd: &str) -> Result<Vec<BodyName>> {
    let mut targets = string_list(cmd, p, "targets")?;
    let has_target_features = !feature_body_refs(s, p, "target_features", cmd)?.is_empty();
    if operation == Operation::Join
        && targets.is_empty()
        && !has_target_features
        && !all_bodies_touched(p, cmd)?
        && string_list(cmd, p, "participants")?.is_empty()
    {
        for sketch in sketches {
            if let Some(body) = shown_face_body(s, *sketch, cmd)? {
                targets.push(body);
                break;
            }
        }
    }
    Ok(targets.into_iter().map(BodyName).collect())
}

/// `all_bodies_touched`, the window's All: with no `targets`, a Join, Cut or Intersect takes every
/// body it touches, at each rebuild, hidden or not, with no default of its own (no body a
/// profile's face is on, no shown bodies kept as participants).
pub(crate) fn all_bodies_touched(p: &Value, cmd: &str) -> Result<bool> {
    match p.get("all_bodies_touched") {
        None => Ok(false),
        Some(Value::Bool(all)) => Ok(*all),
        Some(_) => Err(bad(cmd, "`all_bodies_touched` must be true or false")),
    }
}

/// The bodies a Join, Cut or Intersect that names none may change, less the hidden ones, when
/// some of them are hidden: stored as the feature's `targets`, so a hidden body is left alone
/// (#3961, #6901) and showing it again later doesn't change the model. None when every one is
/// shown; empty when none is. A shown surface body is left out: naming one as a target is
/// refused ("a cut needs a solid"), while an operation that names none skips it (#18083).
pub fn shown_scope(s: &Session) -> Option<Vec<String>> {
    shown_scope_for(s, Operation::Join)
}

/// The shown targets for an operation before an automatic selection is stored by name.
pub fn shown_scope_for(s: &Session, operation: Operation) -> Option<Vec<String>> {
    let st = s.model.state();
    let scope = active_scope(s, &st);
    if scope.iter().all(|b| s.body_visible(&b.name)) {
        return None;
    }
    Some(shown_targets(s, scope, operation))
}

fn shown_targets(s: &Session, mut bodies: Vec<&solidcraft_doc::ModelBody>, operation: Operation) -> Vec<String> {
    bodies.retain(|b| shown_solid(s, b));
    // An automatic cut skips meshes when it has a solid to cut. With only meshes, keep the
    // target so the evaluator can name it and suggest Convert Mesh, as when all bodies are shown.
    if operation == Operation::Cut && bodies.iter().any(|b| !b.body.is_mesh()) {
        bodies.retain(|b| !b.body.is_mesh());
    }
    bodies.into_iter().map(|b| b.name.clone()).collect()
}

fn shown_solid(s: &Session, b: &solidcraft_doc::ModelBody) -> bool {
    s.body_visible(&b.name) && !b.is_surface()
}

/// The bodies a feature of the active component works on when it names none: the component's
/// own. A component with no body of its own (the root of an opened STEP assembly, whose parts
/// are components inside it) works on the bodies of the components inside it whose geometry is
/// in its own frame, as an import places it: a profile sketched on such a part's face meets the
/// part where it is shown (#3223).
fn active_scope<'a>(s: &Session, st: &'a solidcraft_doc::ModelState) -> Vec<&'a solidcraft_doc::ModelBody> {
    let active = s.active_component;
    // A component's envelope stands in for its parts in checks only: it is never worked on.
    let own: Vec<_> = st.bodies.iter().filter(|b| !b.envelope && s.doc.model_body_component(b) == active).collect();
    if !own.is_empty() {
        return own;
    }
    let Some(into_active) = solidcraft_doc::mat_inverse(&s.doc.component_transform(active)) else { return own };
    st.bodies
        .iter()
        .filter(|b| {
            let comp = s.doc.model_body_component(b);
            if b.envelope || !s.doc.component_within(comp, active) {
                return false;
            }
            let frame = s.doc.component_transform(comp);
            let world = s.doc.model_body_offset(b).map_or(frame, |offset| solidcraft_doc::mat_mul(&frame, offset));
            let rel = solidcraft_doc::mat_mul(&into_active, &world);
            rel.iter().flatten().zip(solidcraft_doc::IDENTITY.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-9)
        })
        .collect()
}

/// A thin extrude's wall from its parameters: the sketch's curves it follows (every drawn
/// curve when none are given), its thickness and which side of them it lies on.
/// The profiles whose outline a thin extrude walls (#29484): its `profiles`, when given. They
/// take the place of `curves`, so the two are not given together.
fn thin_outline(s: &Session, p: &Value, sketch: u64, cmd: &str) -> Result<Option<ProfileSel>> {
    if p.get("profiles").is_none_or(Value::is_null) {
        return Ok(None);
    }
    if p.get("curves").is_some_and(|v| !v.is_null()) {
        return Err(bad(cmd, "a thin extrude follows `curves` or the outline of `profiles`, not both"));
    }
    sketch_profiles(s, p, sketch, cmd).map(Some)
}

/// A thin extrude's wall from its parameters: along `curves`, or with `outline` (its picked
/// profiles) along their outline, its `curves` then the curves of that outline.
fn thin_param(s: &Session, p: &Value, sketch: u64, cmd: &str, outline: Option<&ProfileSel>) -> Result<ThinWall> {
    let st = s.model.state();
    let ss = st.sketch(sketch).ok_or_else(|| bad(cmd, "the sketch is not evaluated"))?;
    let mut curves = string_list(cmd, p, "curves")?;
    if let Some(selection) = outline {
        let indices = solidcraft_doc::profile_selection_indices(ss, selection).map_err(|e| bad(cmd, e.to_string()))?;
        let mut seen = std::collections::BTreeSet::new();
        curves = indices.iter().filter_map(|i| ss.profiles.get(*i)).flat_map(|p| p.curve_ids()).filter(|c| seen.insert(c.clone())).collect();
    } else if curves.is_empty() {
        curves =
            ss.sketch.curves.iter().filter(|c| !c.construction && !c.centerline && !c.infinite && c.link.is_none()).map(|c| c.id.clone()).collect();
    }
    if curves.is_empty() || curves.len() > 1000 {
        return Err(bad(cmd, "a thin extrude needs 1…1000 sketch curves (`curves`)"));
    }
    if let Some(c) = curves.iter().find(|c| ss.sketch.curve_index(c).is_none()) {
        return Err(bad(cmd, format!("no curve `{c}` in the sketch")));
    }
    let thickness = req_expr(cmd, p, "thickness")?;
    check_expr(s, &thickness, Kind::Length, cmd, "thickness")?;
    let side = match str_(p, "side") {
        None => ThinSide::Center,
        Some(o) => ThinSide::parse(o).ok_or_else(|| bad(cmd, format!("unknown side `{o}` (center, inside, outside or two_sides)")))?,
    };
    let thickness2 = optional_expr(p, "thickness2", cmd)?;
    match (&thickness2, side) {
        (Some(t), ThinSide::TwoSides) => check_expr(s, t, Kind::Length, cmd, "thickness2")?,
        (None, ThinSide::TwoSides) => return Err(bad(cmd, "`side: two_sides` needs `thickness2` (the thickness outside)")),
        (Some(_), _) => return Err(bad(cmd, "`thickness2` goes with `side: two_sides`")),
        (None, _) => {}
    }
    let whole_curves = match p.get("whole_curves").filter(|v| !v.is_null()) {
        None => true,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`whole_curves` must be true or false"))?,
    };
    let close_ends = match p.get("close_ends").filter(|v| !v.is_null()) {
        None => ThinEnds::None,
        Some(v) => v.as_str().and_then(ThinEnds::parse).ok_or_else(|| bad(cmd, "`close_ends` must be none, start, end or both"))?,
    };
    let thin = ThinWall { curves, thickness, side, thickness2, whole_curves, outline: outline.is_some(), close_ends };
    // Refuse a wall that can't be built now, with the reason, rather than a failed feature.
    thin_regions(s, ss, &thin, outline.unwrap_or(&ProfileSel::All)).map_err(|e| bad(cmd, e))?;
    Ok(thin)
}

/// The regions of a thin wall in its (solved) sketch, with the current parameter values; with
/// [`ThinWall::outline`], along the outline of `profiles`.
fn thin_regions(
    s: &Session,
    ss: &solidcraft_doc::SolvedSketch,
    thin: &ThinWall,
    profiles: &ProfileSel,
) -> std::result::Result<Vec<cad_values::Region2>, String> {
    let length = |e: &str| built_length(s, &s.doc.with_design_unit(e, Kind::Length)).map_err(|e| e.to_string());
    let t = length(&thin.thickness)?;
    let (inside, outside) = match thin.side {
        ThinSide::Center => (t / 2.0, t / 2.0),
        ThinSide::Inside => (t, 0.0),
        ThinSide::Outside => (0.0, t),
        ThinSide::TwoSides => (t, length(thin.thickness2.as_deref().unwrap_or("0"))?),
    };
    let curves = solidcraft_doc::thin_wall_paths(ss, thin, profiles).map_err(|e| e.to_string())?;
    solidcraft_sketch::thin_wall_regions(&curves, inside, outside).map_err(|e| format!("thin wall: {e}"))
}

/// Why a thin extrude takes no Profile Offset.
const THIN_PROFILE_OFFSET: &str = "`profile_offset` moves the sides of a filled profile; a thin wall takes `thickness` and `side`";
/// Why a surface extrude takes no Profile Offset.
pub(super) const SURFACE_PROFILE_OFFSET: &str = "not supported yet: `profile_offset`; offset the curves in the sketch";

/// Whether a Profile Offset of `d` is none: a plain 0 is the profile as drawn, which saves
/// nothing; a formula is kept, as its parameters can change.
fn is_no_profile_offset(s: &Session, d: &str) -> bool {
    solidcraft_doc::expr::is_literal(d) && s.doc.eval(d, Kind::Length).is_ok_and(|d| d == 0.0)
}

/// The Profile Offset an edit leaves in `kind`, held to the rules of the commands that make it
/// (#36952 review): a plain 0 is not saved, and a thin wall or a surface extrude takes none. Saved
/// on a thin extrude, a 0 would come before the thickness in the order the input names are kept
/// in. Pinned by `an_edit_keeps_the_rules_of_a_profile_offset`.
pub(super) fn check_edited_profile_offset(s: &Session, kind: &mut FeatureKind, cmd: &str) -> Result<()> {
    let (extent, refused) = match kind {
        FeatureKind::Extrude { extent, thin, .. } => (extent, thin.is_some().then_some(THIN_PROFILE_OFFSET)),
        FeatureKind::SurfaceExtrude { extent, .. } => (extent, Some(SURFACE_PROFILE_OFFSET)),
        _ => return Ok(()),
    };
    if extent.profile_offset.as_deref().is_some_and(|d| is_no_profile_offset(s, d)) {
        extent.profile_offset = None;
    }
    match refused {
        Some(why) if extent.profile_offset.is_some() => Err(bad(cmd, why)),
        _ => Ok(()),
    }
}

/// An extrude's extent from its parameters: distance (or through all, or to an object), the
/// side(s), a second distance, a start offset, a taper, and from an object.
pub(super) fn extent_param(s: &Session, p: &Value, cmd: &str) -> Result<Extent> {
    // `extent` is only the keyword; an object (the shape a feature stores) or any other value
    // would be dropped unseen, with the distance and taper beside it used instead (#31759).
    if p.get("extent").is_some_and(|v| {
        !v.is_null() && !str_(p, "extent").is_some_and(|e| e.eq_ignore_ascii_case("through_all") || e.eq_ignore_ascii_case("to_next"))
    }) {
        return Err(bad(cmd, "`extent` must be through_all or to_next; give the distance and taper at the top level (`distance`, `taper`)"));
    }
    let through_all = bool_(p, "through_all").unwrap_or(false) || str_(p, "extent").is_some_and(|e| e.eq_ignore_ascii_case("through_all"));
    let to_object = p.get("to").is_some();
    let (to, to_ref) = object_param(s, p.get("to"), cmd, "to", "on the face, vertex or point to extrude to")?;
    let (from, from_ref) = object_param(s, p.get("from"), cmd, "from", "on the face or point to start from")?;
    let distance = if through_all || to_object || to_next_given(p) {
        optional_expr(p, "distance", cmd)?.unwrap_or_else(|| "0".into())
    } else {
        req_expr(cmd, p, "distance")?
    };
    check_expr(s, &distance, Kind::Length, cmd, "distance")?;
    let taper = optional_expr(p, "taper", cmd)?;
    if let Some(t) = &taper {
        check_expr(s, t, Kind::Angle, cmd, "taper")?;
    }
    let corner = match p.get("corner") {
        None => None,
        Some(value) => Some(serde_json::from_value(value.clone()).map_err(|_| bad(cmd, "`corner` must be preserve_curvature, tangent or round"))?),
    };
    let direction = match str_(p, "direction").map(str::to_ascii_lowercase).as_deref() {
        None | Some("positive") | Some("one_side") => Direction::Positive,
        Some("negative") | Some("reverse") | Some("flip") => Direction::Negative,
        Some("symmetric") => Direction::Symmetric,
        Some(o) => return Err(bad(cmd, format!("unknown direction `{o}`"))),
    };
    // The second side of Two Sides takes the extent types of the first (#18691). Its distance is
    // then unused, and kept as 0 as the first side's is.
    let through_all2 = bool_(p, "through_all2").unwrap_or(false);
    let (to2, to2_ref) = object_param(s, p.get("to2"), cmd, "to2", "on the face, vertex or point the second side extrudes to")?;
    if through_all2 && to2.is_some() {
        return Err(bad(cmd, "give `through_all2` or `to2` for the second side, not both"));
    }
    if (through_all2 || to2.is_some()) && direction == Direction::Symmetric {
        return Err(bad(cmd, "`through_all2` and `to2` are for Two Sides: give direction positive or negative, not symmetric"));
    }
    let to_offset2 = optional_expr(p, "to_offset2", cmd)?;
    if let Some(d) = &to_offset2 {
        check_expr(s, d, Kind::Length, cmd, "to_offset2")?;
    }
    let distance2 = optional_expr(p, "distance2", cmd)?;
    let distance2 = if through_all2 || to2.is_some() { Some(distance2.unwrap_or_else(|| "0".into())) } else { distance2 };
    if let Some(d) = &distance2 {
        check_expr(s, d, Kind::Length, cmd, "distance2")?;
    }
    // The second side's taper, as `thickness2` goes with a two-sided wall.
    let taper2 = optional_expr(p, "taper2", cmd)?;
    match (&taper2, &distance2) {
        (Some(t), Some(_)) => check_expr(s, t, Kind::Angle, cmd, "taper2")?,
        (Some(_), None) => return Err(bad(cmd, "`taper2` goes with `distance2` (the second side's taper)")),
        (None, _) => {}
    }
    let start_offset = optional_expr(p, "start_offset", cmd)?;
    if let Some(d) = &start_offset {
        check_expr(s, d, Kind::Length, cmd, "start_offset")?;
    }
    let profile_offset = optional_expr(p, "profile_offset", cmd)?;
    if let Some(d) = &profile_offset {
        check_expr(s, d, Kind::Length, cmd, "profile_offset")?;
    }
    let profile_offset = profile_offset.filter(|d| !is_no_profile_offset(s, d));
    let to_offset = optional_expr(p, "to_offset", cmd)?;
    let symmetric_offset = bool_(p, "symmetric_offset").unwrap_or(false);
    // A Join To Object can leave the body it runs to apart (#19671): the extent says so, and the
    // command refuses it where no body would be taken.
    let to_body_apart = match p.get("to_body_apart") {
        None => false,
        Some(Value::Bool(apart)) => *apart,
        Some(_) => return Err(bad(cmd, "`to_body_apart` must be true or false")),
    };
    // A symmetric distance the call doesn't qualify is the total, split evenly around the start
    // plane, for solid and surface extrudes alike.
    let convention = match p.get("convention") {
        None => solidcraft_doc::ExtrudeConvention::TotalDistance,
        Some(value) => serde_json::from_value(value.clone()).map_err(|_| bad(cmd, "`convention` must be total_distance or legacy_per_side"))?,
    };
    let extend = match p.get("extend_to_face") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`extend_to_face` must be true or false")),
    };
    if extend && !to_object {
        return Err(bad(cmd, "`extend_to_face` needs `to` (the face to extend)"));
    }
    Ok(Extent {
        distance,
        convention,
        direction,
        distance2,
        start_offset,
        symmetric_offset,
        through_all,
        second_follows_first: false,
        through_all_to_corner: through_all,
        through_all_by_direction: false,
        taper,
        taper2,
        corner,
        to,
        to_offset,
        from,
        to_body_apart,
        through_all2,
        to2,
        to_offset2,
        from_level: false,
        pick_clamped: false,
        from_curved_level: false,
        picked_placements: Vec::new(),
        one_sided_direction: None,
        to_ref,
        from_ref,
        to2_ref,
        extend_to_face: extend,
        to_snapped_face: false,
        to_guessed_end: false,
        to_next: false,
        profile_offset,
    })
}

/// What [`object_target`] finds.
enum ObjectTarget {
    Point(Vec3),
    Level(f64),
}

/// Where a To / From Object parameter lies for an extrude from `base` along `n` (#8527): a
/// point (given, or a construction point), or the level along `n` where a plane meets the line
/// from `base`. `component` is the frame `base` is in: the active component's for a sketch, the
/// root's for faces picked in the world. `None` when it can't be found, or for a plane the line
/// never meets.
fn object_target(s: &Session, v: &Value, base: Vec3, n: Vec3, component: u64) -> Option<ObjectTarget> {
    if let Some(p) = vec3(v) {
        return Some(ObjectTarget::Point(p));
    }
    let r = ObjectRef(super::construct::geo(s, Some(v), "solid.extrude", "to").ok()?);
    let (vals, _) = s.doc.param_values();
    match solidcraft_doc::construct::object_at_in(&s.doc, &vals, &s.model.state(), component, &r).ok()? {
        ObjectAt::Point(q) => Some(ObjectTarget::Point(q)),
        ObjectAt::Plane(pl) => {
            let sketch = cad_values::Plane::from_normal(base, n)?;
            solidcraft_kernel::level_on_plane(&sketch, base, &pl).ok().map(ObjectTarget::Level)
        }
    }
}

/// A To / From Object parameter: a point `[x, y, z]` (`what` says on what), or a construction
/// plane or point the extent follows (#8527): `{plane: XY|name}` or a plane's name,
/// `{construct_point: name}`, or a point of a sketch, `{sketch, point}` (#29553). A reference
/// also gives the pick a point on it, so the extent still reads as To / From Object.
fn object_param(s: &Session, v: Option<&Value>, cmd: &str, key: &str, what: &str) -> Result<(Option<FacePick>, Option<ObjectRef>)> {
    let Some(v) = v else { return Ok((None, None)) };
    if let Some(p) = vec3(v) {
        return Ok((Some(FacePick(p)), None));
    }
    let wrong = || {
        bad(
            cmd,
            format!(
                "`{key}` must be a point [x, y, z] {what}, a plane ({{plane: XY|name}}), a construction point ({{construct_point: name}}) or a sketch point ({{sketch, point}})"
            ),
        )
    };
    if !v.is_object() && !v.is_string() {
        return Err(wrong());
    }
    let r = ObjectRef(super::construct::geo(s, Some(v), cmd, key)?);
    if !matches!(r.0, GeoRef::Plane { .. } | GeoRef::ConstructPoint { .. } | GeoRef::SketchPoint { .. } | GeoRef::Origin) {
        return Err(wrong());
    }
    let (vals, _) = s.doc.param_values();
    let at = match solidcraft_doc::construct::object_at_in(&s.doc, &vals, &s.model.state(), s.active_component, &r) {
        Ok(ObjectAt::Point(q)) => q,
        Ok(ObjectAt::Plane(pl)) => pl.origin,
        Err(e) => return Err(bad(cmd, format!("`{key}`: {e}"))),
    };
    Ok((Some(FacePick(at)), Some(r)))
}

/// `fixed` of a face extrude or revolve: the face's plane as a fixed plane ([`super::face::sketch_of_face`]).
fn fixed_param(p: &Value, cmd: &str) -> Result<bool> {
    match p.get("fixed") {
        None => Ok(false),
        Some(Value::Bool(fixed)) => Ok(*fixed),
        Some(_) => Err(bad(cmd, "`fixed` must be true or false")),
    }
}

fn revolve(s: &mut Session, p: &Value) -> Result<Value> {
    super::extrude_component::construct(s, p, "solid.revolve", revolve_body)
}

/// Whether a revolve's `direction` splits the angle: `symmetric`, in any case. `positive`, in
/// any case, is the one way a revolve turns anyway, so it is false, as no `direction` or `null`
/// is (`symmetric: true` may still split the angle). Every other text, and any value that is not
/// text, is refused whatever the parameter check, as `solid.extrude` refuses a direction text it
/// does not know.
pub(super) fn revolve_direction_symmetric(p: &Value, cmd: &str) -> Result<bool> {
    match p.get("direction") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::String(d)) if d.eq_ignore_ascii_case("symmetric") => Ok(true),
        Some(Value::String(d)) if d.eq_ignore_ascii_case("positive") => Ok(false),
        Some(other) => {
            let shown = other.as_str().map_or_else(|| other.to_string(), str::to_string);
            Err(bad(cmd, format!("unknown direction `{shown}`: a revolve takes symmetric or positive")))
        }
    }
}

/// The revolve `p` asks for, in the active component.
fn revolve_body(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.revolve";
    // A planar body face revolves like a profile (its edges projected into a sketch on it).
    let (sketch, face_profile, face_body) = match p.get("face").and_then(vec3) {
        Some(fp) => {
            let (id, inside, body) = super::face::sketch_of_face(s, fp, cmd, str_(p, "face_body"), fixed_param(p, cmd)?)?;
            s.active_sketch = None;
            s.sketching_view = None;
            (id, Some(ProfileSel::Points { points: vec![inside] }), Some(body))
        }
        None => (feature_sketch(s, p, cmd)?, None, None),
    };
    let axis = axis_param(s, sketch, p, cmd)?;
    let angle = optional_expr(p, "angle", cmd)?.unwrap_or_else(|| "360 deg".into());
    check_expr(s, &angle, Kind::Angle, cmd, "angle")?;
    let profiles = match face_profile {
        Some(f) => f,
        None => profiles_or_default(s, p, sketch, cmd)?,
    };
    let angle2 = optional_expr(p, "angle2", cmd)?;
    if let Some(a) = &angle2 {
        check_expr(s, a, Kind::Angle, cmd, "angle2")?;
    }
    // A point, or a construction plane or point the revolve follows (#8527), or a planar face
    // ({face: [x, y, z]}), whose plane it ends in.
    // A face's plane is already in the active component's frame, as captured or as saved: it is
    // put in, with the point on it, after the rest of the feature is mapped there.
    let (to, to_ref, face_plane) = match p.get("to") {
        Some(v) if v.get("face").is_some() && vec3(v).is_none() => {
            let plane = super::sketch::face::capture(s, v, cmd)?;
            super::sketch::face::capture_positions(s, &plane)?;
            let at = match &plane {
                PlaneRef::Face { at, .. } => *at,
                PlaneRef::Custom { plane } => plane.origin,
                _ => return Err(bad(cmd, "`to`: the face gives no plane to end in")),
            };
            (None, None, Some((FacePick(at), ObjectRef(GeoRef::Plane { plane }))))
        }
        // A revolve also ends in a planar face, so the wording for a wrong `to` names it.
        v => match object_param(s, v, cmd, "to", "to turn to").map_err(|e| match e {
            crate::EngineError::BadParams { cmd, msg } => crate::EngineError::BadParams {
                cmd,
                msg: msg.replace(
                    "a construction point ({construct_point: name}) or a sketch point ({sketch, point})",
                    "a construction point ({construct_point: name}), a sketch point ({sketch, point}) or a planar face ({face: [x, y, z]})",
                ),
            },
            e => e,
        })? {
            (Some(at), Some(r)) if matches!(r.0, GeoRef::Plane { plane: PlaneRef::Face { .. } }) => (None, None, Some((at, r))),
            (to, to_ref) => (to, to_ref, None),
        },
    };
    let symmetric = revolve_direction_symmetric(p, cmd)? || bool_(p, "symmetric").unwrap_or(false);
    let convention = match p.get("convention") {
        None => solidcraft_doc::RevolveConvention::SketchNormal,
        Some(value) => serde_json::from_value(value.clone()).map_err(|_| bad(cmd, "`convention` must be sketch_normal or legacy_axis_start"))?,
    };
    let join_profile_arcs = match p.get("join_profile_arcs") {
        None => true,
        Some(Value::Bool(join)) => *join,
        Some(_) => return Err(bad(cmd, "`join_profile_arcs` must be a boolean")),
    };
    // A Revolve asked to keep its arcs' pieces (as saved before arc joining) keeps its spans too.
    let join_profile_curves = match p.get("join_profile_curves") {
        None => join_profile_arcs,
        Some(Value::Bool(join)) => *join,
        Some(_) => return Err(bad(cmd, "`join_profile_curves` must be a boolean")),
    };
    let operation = operation(p, cmd)?;
    let mut targets = face_join_targets(s, p, operation, &[sketch], cmd)?;
    let unnamed = targets.is_empty() && !all_bodies_touched(p, cmd)? && string_list(cmd, p, "participants")?.is_empty();
    if let Some(body) = face_body.as_deref().filter(|_| unnamed && operation != Operation::NewBody) {
        // A cut changes the picked body only inside the active component (`cut_scope`).
        let st = s.model.state();
        let inside = st.body(body).is_some_and(|b| s.doc.component_within(s.doc.model_body_component(b), s.active_component));
        if operation == Operation::Join || inside {
            body_reachable(s, body, &[])?;
        }
    }
    let target_features = feature_body_refs(s, p, "target_features", cmd)?;
    // A fixed plane keeps no attachment to the face, so its body is the one picked.
    if unnamed && target_features.is_empty() && operation == Operation::Join {
        targets.extend(face_body.clone().map(BodyName));
    }
    // From a profile on a body's face in a component inside the active one, a cut changes that
    // body too, as an extrude's does (#5679).
    let mut p = std::borrow::Cow::Borrowed(p);
    if target_features.is_empty()
        && let Some(parts) = cut_scope(s, &p, operation, sketch, face_body, cmd)?
    {
        p.to_mut()["participants"] = json!(parts);
    }
    let kind = FeatureKind::Revolve {
        sketch: SketchId(sketch),
        profiles,
        axis,
        angle,
        operation,
        targets,
        target_features,
        angle2,
        symmetric,
        convention,
        join_profile_arcs,
        join_profile_curves,
        to,
        to_ref,
    };
    let Some(face_plane) = face_plane else { return add_feature(s, &p, kind) };
    let mut kind = kind;
    super::component::to_active_frame(s, &mut kind);
    if let FeatureKind::Revolve { to, to_ref, .. } = &mut kind {
        let (at, plane) = face_plane;
        *to = Some(at);
        *to_ref = Some(plane);
    }
    add_feature_in(s, &p, kind, false)
}

/// A revolve axis of `sketch` from its parameter: a sketch line id, the sketch's x or y axis (also
/// as saved: {type: sketch_axis, axis: x|y}), a world axis (also as saved: {type: world, axis:
/// X|Y|Z}), a construction axis by name
/// (followed when it is edited), a component origin axis (saved as its datum, so it follows the
/// placement), {origin, dir} (each origin coordinate a number or an expression over
/// the parameters, which the axis follows), {sketch, curve} (a line of another sketch, followed in
/// that sketch, #6548; also as saved: {type: sketch_line, …}), or an edge
/// or round face of the model ({edge|face: [x,y,z]}), which the revolve follows as the model
/// changes. A line of the sketch wins over a construction axis of the same name.
pub(crate) fn axis_param(s: &Session, sketch: u64, p: &Value, cmd: &str) -> Result<AxisRef> {
    if let Some((geo, ..)) = super::construct::model_axis_param(s, p.get("axis"), cmd)? {
        return Ok(AxisRef::Model { geo });
    }
    if let Some(o) = p.get("axis").filter(|v| v.is_object()) {
        if str_(o, "type") == Some("sketch_axis") {
            let axis = str_(o, "axis").filter(|a| matches!(*a, "x" | "y")).ok_or_else(|| bad(cmd, "sketch axis requires `axis` to be x or y"))?;
            return Ok(AxisRef::SketchAxis { axis: axis.into() });
        }
        if str_(o, "type") == Some("world") {
            let axis =
                str_(o, "axis").filter(|a| matches!(*a, "X" | "Y" | "Z")).ok_or_else(|| bad(cmd, "world axis requires `axis` to be X, Y or Z"))?;
            return Ok(AxisRef::World { axis: axis.into() });
        }
        if let Some(curve) = str_(o, "curve") {
            // A line of a named sketch: kept qualified so it follows that sketch, not the profile's (#6548).
            let owner = o.get("sketch").map(|v| sketch_id(s, Some(v), cmd, "axis.sketch")).transpose()?;
            return Ok(AxisRef::SketchLine { curve: curve.into(), sketch: owner });
        }
        let origin = point_param(s, o, "origin", cmd)?.unwrap_or_else(|| solidcraft_doc::point_expr(Vec3::ZERO));
        let dir = match o.get("dir") {
            None => return Err(bad(cmd, "axis needs `dir`")),
            Some(v) => direction3(v).ok_or_else(|| bad(cmd, "axis `dir` must be a direction [x, y, z] of numbers"))?,
        };
        return Ok(AxisRef::Line { origin, dir: Dir(dir) });
    }
    // A construction axis, kept by its id (#28953); the world and sketch axes and the sketch's
    // own lines come first, as they always did.
    let construction = match str_(p, "axis") {
        Some(name) if !matches!(name, "X" | "Y" | "Z" | "x" | "y") && !is_sketch_line(s, sketch, name) => construction_axis(s, name, cmd)?,
        _ => None,
    };
    if let Some(axis) = construction {
        return Ok(AxisRef::Construction { feature: axis.id.into() });
    }
    match str_(p, "axis") {
        Some(a @ ("X" | "Y" | "Z")) => Ok(AxisRef::World { axis: a.into() }),
        Some(a @ ("x" | "y")) => Ok(AxisRef::SketchAxis { axis: a.into() }),
        // A component origin axis: saved as its datum, so the revolve follows the placement.
        Some(name) if !is_sketch_line(s, sketch, name) => {
            match crate::origins::datum(name).filter(|d| matches!(d.item, DatumItem::X | DatumItem::Y | DatumItem::Z)) {
                Some(datum) => Ok(AxisRef::Model { geo: solidcraft_doc::construct::GeoRef::Datum { datum } }),
                None => Ok(AxisRef::SketchLine { curve: name.into(), sketch: None }),
            }
        }
        Some(id) => Ok(AxisRef::SketchLine { curve: id.into(), sketch: None }),
        None => {
            Err(bad(cmd, "`axis` must be a sketch line id, x, y (sketch axes), X, Y, Z, a construction axis, {origin, dir} or {edge|face: [x,y,z]}"))
        }
    }
}

/// Whether `curve` is a curve of the sketch feature `sketch`.
fn is_sketch_line(s: &Session, sketch: u64, curve: &str) -> bool {
    matches!(s.doc.feature(sketch).map(|f| &f.kind), Some(FeatureKind::Sketch { sketch, .. }) if sketch.curve_index(curve).is_some())
}

/// The construction axis `key` finds: its id, or its name in any letter case. A name that several
/// construction features share is refused with their ids (#28953).
fn construction_axis<'a>(s: &'a Session, key: &str, cmd: &str) -> Result<Option<&'a solidcraft_doc::Feature>> {
    Ok(super::construct::construction_feature(s, key, "construction axis", cmd)?.filter(|f| matches!(f.kind, FeatureKind::ConstructionAxis { .. })))
}

/// A size given both as a radius and as a diameter must say one thing: the radius is used, so a
/// diameter that is not twice it would be dropped without a word. Refused when both numbers can
/// be read now.
fn radius_and_diameter_agree(s: &Session, p: &Value, cmd: &str, (radius_key, diameter_key): (&str, &str)) -> Result<()> {
    let (Some(r), Some(d)) = (optional_expr(p, radius_key, cmd)?, optional_expr(p, diameter_key, cmd)?) else { return Ok(()) };
    let read = |e: &Expr| built_length(s, &s.doc.with_design_unit(e, Kind::Length));
    // They agree when they differ by under 1e-4 of the size (the sketch's own point tolerance
    // scaled by the size), so a diameter rounded to four or five figures still builds.
    if let (Ok(r), Ok(d)) = (read(&r), read(&d))
        && (2.0 * r - d).abs() > 1e-4 * d.abs().max((2.0 * r).abs()).max(1e-9)
    {
        return Err(bad(
            cmd,
            format!(
                "`{radius_key}` {r} mm is a diameter of {} mm, not the `{diameter_key}` {d} mm: give `{radius_key}` or `{diameter_key}`, not two sizes that differ",
                2.0 * r
            ),
        ));
    }
    Ok(())
}

fn radius_expr(s: &Session, p: &Value, cmd: &str) -> Result<Expr> {
    radius_and_diameter_agree(s, p, cmd, ("radius", "diameter"))?;
    match (optional_expr(p, "radius", cmd)?, optional_expr(p, "diameter", cmd)?) {
        (Some(r), _) => Ok(r),
        (None, Some(d)) => {
            let [d] = length_operands(s, [(&d, &typed_length_unit(s))]);
            Ok(format!("({d}) / 2").into())
        }
        _ => Err(bad(cmd, "needs `radius` or `diameter`")),
    }
}

/// The unit a bare length typed into a command means: the design's units. (A point's bare
/// coordinates, and a bare number already stored in a feature, are millimetres.)
pub(super) fn typed_length_unit(s: &Session) -> String {
    solidcraft_doc::expr::length_unit_or_mm(&s.doc.units).to_string()
}

/// The lengths a command works one expression out from (a radius from a diameter, a pitch from
/// a height), each with the unit a bare number means where it came from. Bare numbers get that
/// unit written in, so the expression keeps the meaning they had: inside a larger expression a
/// bare number is read in the design's units of the moment, and changing them would resize the
/// part (#716). Next to a unit-less expression that is not a bare number (`2 * 5`, a unit-less
/// parameter), which is read in the design's units itself, they stay bare and are read with it,
/// as before. A formula's `=` (`=w`) is left out, as the expression goes inside a larger one.
pub(super) fn length_operands<const N: usize>(s: &Session, operands: [(&str, &str); N]) -> [String; N] {
    use solidcraft_doc::expr::{is_bare_number, without_formula_marker};
    let follows = operands.iter().any(|(e, _)| !is_bare_number(e) && s.doc.eval(e, Kind::Unitless).is_ok());
    operands.map(|(e, unit)| {
        let operand = without_formula_marker(e).trim();
        if !follows && is_bare_number(e) { format!("{operand} {unit}") } else { operand.to_string() }
    })
}

/// A placement point: `[x, y, z]` (or `{x, y, z}`) of numbers (mm) or length expressions;
/// the origin when it is not given. Anything else is refused (never read as the origin).
pub(super) fn point_param(s: &Session, p: &Value, key: &str, cmd: &str) -> Result<Option<PointExpr>> {
    let Some(v) = p.get(key) else { return Ok(None) };
    let want = || bad(cmd, format!("`{key}` must be a point [x, y, z] of numbers or length expressions"));
    let coords: Vec<&Value> = match v {
        Value::Array(a) if a.len() == 3 => a.iter().collect(),
        Value::Object(o) => ["x", "y", "z"].iter().map(|k| o.get(*k)).collect::<Option<Vec<_>>>().ok_or_else(want)?,
        _ => return Err(want()),
    };
    let mut out = PointExpr::default();
    for (slot, (c, axis)) in out.iter_mut().zip(coords.into_iter().zip(["x", "y", "z"])) {
        let e = expr(&json!({ "v": c }), "v").ok_or_else(want)?;
        let x = typed_value(&s.doc, &e, Kind::Length).map_err(|err| bad(cmd, format!("{key} {axis}: {err}")))?;
        if !(x.is_finite() && x.abs() < 1e9) {
            return Err(bad(cmd, format!("{key} {axis} is out of range")));
        }
        *slot = e;
    }
    Ok(Some(out))
}

/// A given `axis` read without the design as X, Y or Z (trimmed, any case), else a non-zero
/// `[x, y, z]`, normalized.
pub(crate) fn axis_dir_form(v: &Value) -> std::result::Result<Vec3, &'static str> {
    match v {
        Value::String(a) => match a.trim().to_ascii_uppercase().as_str() {
            "X" => Ok(Vec3::X),
            "Y" => Ok(Vec3::Y),
            "Z" => Ok(Vec3::Z),
            _ => Err("`axis` must be X, Y, Z or [x, y, z]"),
        },
        v => direction3(v).and_then(|a| a.normalized()).ok_or("`axis` must be X, Y, Z or a non-zero [x, y, z]"),
    }
}

/// What a cylinder's `axis` (#18822) is read as, without the design: X, Y, Z or a non-zero
/// `[x, y, z]` of numbers as [`axis_dir_form`] reads them (normalized, saved as numbers), else
/// `[x, y, z]` (or `{x, y, z}`) whose components are numbers or unitless expressions, kept as
/// given. Whether those evaluate, and to a direction that isn't zero, needs the design.
pub(crate) fn axis_expr_form(v: &Value) -> std::result::Result<solidcraft_doc::DirExpr, &'static str> {
    if let Ok(d) = axis_dir_form(v) {
        return Ok(solidcraft_doc::dir_expr(d));
    }
    let coords: Vec<&Value> = match v {
        Value::Array(a) if a.len() == 3 => a.iter().collect(),
        Value::Object(o) => ["x", "y", "z"].iter().filter_map(|k| o.get(*k)).collect(),
        _ => Vec::new(),
    };
    // Three numbers: a direction however short or long, refused only when zero.
    if coords.len() == 3 && coords.iter().all(|c| c.is_number()) {
        let n: Option<Vec<f64>> = coords.iter().map(|c| c.as_f64().filter(|x| x.is_finite())).collect();
        return n
            .and_then(|n| <[f64; 3]>::try_from(n).ok())
            .and_then(|[x, y, z]| solidcraft_doc::unit_direction(Vec3::new(x, y, z)))
            .map(solidcraft_doc::dir_expr)
            .ok_or("`axis` must be X, Y, Z or a non-zero [x, y, z]");
    }
    if coords.len() != 3 {
        return axis_dir_form(v).map(solidcraft_doc::dir_expr);
    }
    let parts: Option<Vec<Expr>> = coords.into_iter().map(|c| expr(&json!({ "v": c }), "v")).collect();
    parts
        .and_then(|p| <[Expr; 3]>::try_from(p).ok())
        .ok_or("`axis` must be X, Y, Z or [x, y, z] of numbers or unitless expressions such as \"-sin(t)\"")
}

/// A primitive's `axis`, as the cylinder, the cone and the coil read it (#18822, #21932): what
/// [`axis_expr_form`] reads, each component evaluated now as a number without a unit. Returns
/// the expressions to keep and the direction they give now.
pub(super) fn axis_expr_param(s: &Session, p: &Value, cmd: &str) -> Result<(solidcraft_doc::DirExpr, Vec3)> {
    let Some(v) = p.get("axis") else { return Ok((solidcraft_doc::dir_expr(Vec3::Z), Vec3::Z)) };
    let d = axis_expr_form(v).map_err(|why| bad(cmd, why))?;
    dir_expr_now(s, d, "axis", cmd)
}

/// A hole's `direction` (#21932): `[x, y, z]` (or `{x, y, z}`) of numbers or unitless
/// expressions, read as an axis is but without X, Y or Z by name, evaluated now.
pub(super) fn hole_direction_param(s: &Session, v: &Value, cmd: &str) -> Result<(solidcraft_doc::DirExpr, Vec3)> {
    let d = if v.is_string() { None } else { axis_expr_form(v).ok() };
    let d = d.ok_or_else(|| bad(cmd, "`direction` must be a non-zero [x, y, z] of numbers or unitless expressions such as \"-sin(t)\""))?;
    dir_expr_now(s, d, "direction", cmd)
}

/// Whether a hole redefined with `given` as its `direction` points another way than the
/// `stored` one, both as they evaluate now. Two directions are the same when their unit vectors
/// point one way to within the kernel's `same_direction` (about 0.008 degrees): a direction sent
/// back as stored is the same, one the user typed differently is not. No direction, or one that
/// cannot be read (the command refuses it itself), is not a change. A stored direction that no
/// longer evaluates is no direction to compare with, so a direction given now is a change.
pub(super) fn hole_direction_changed(s: &Session, stored: &solidcraft_doc::DirExpr, given: Option<&Value>) -> bool {
    let Some(given) = given.filter(|v| !v.is_null()) else { return false };
    let Ok((_, new)) = hole_direction_param(s, given, "solid.hole") else { return false };
    // A stored direction that can no longer be evaluated (a parameter the design no longer has, a
    // component expression with a length unit) is not a direction to compare with: the one given
    // now is a change, so the hole takes it and drops `mirror_outward`.
    let Ok((_, old)) = dir_expr_now(s, stored.clone(), "direction", "solid.hole") else { return true };
    !solidcraft_kernel::points::same_direction([new.x, new.y, new.z], [old.x, old.y, old.z])
}

/// The direction `d` gives with the parameters now, each component a number without a unit;
/// `key` names it in a refusal. One that uses no parameter is kept as numbers, normalized.
pub(super) fn dir_expr_now(s: &Session, d: solidcraft_doc::DirExpr, key: &str, cmd: &str) -> Result<(solidcraft_doc::DirExpr, Vec3)> {
    let mut now = [0.0; 3];
    for ((slot, e), axis) in now.iter_mut().zip(&d).zip(["x", "y", "z"]) {
        // A parameter added as a plain number is a length, which a direction can't take as it is.
        let x = typed_value(&s.doc, e, Kind::Unitless).map_err(|err| {
            let hint = if typed_value(&s.doc, e, Kind::Length).is_ok() {
                let noun = if key == "axis" { "an axis" } else { "a direction" };
                format!(" ({noun} has no unit: divide a length by its unit, as in `n / 1 mm`)")
            } else {
                String::new()
            };
            bad(cmd, format!("{key} {axis}: {err}{hint}"))
        })?;
        if !x.is_finite() {
            return Err(bad(cmd, format!("{key} {axis} is not a finite number")));
        }
        *slot = x;
    }
    let [x, y, z] = now;
    let dir = solidcraft_doc::unit_direction(Vec3::new(x, y, z))
        .ok_or_else(|| bad(cmd, format!("`{key}` is [0, 0, 0] with these parameter values: give a direction that isn't zero")))?;
    // An axis that uses no parameter is a fixed direction: saved normalized, as numbers, the
    // way an axis given as numbers is.
    if d.iter().all(|e| solidcraft_doc::expr::references(e).is_empty()) {
        return Ok((solidcraft_doc::dir_expr(dir), dir));
    }
    Ok((d, dir))
}

fn prim_box(s: &mut Session, p: &Value) -> Result<Value> {
    super::extrude_component::construct(s, p, "solid.box", prim_box_body)
}

/// The box `p` asks for, in the active component.
fn prim_box_body(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.box";
    let (l, w, h) = (req_expr(cmd, p, "length")?, req_expr(cmd, p, "width")?, req_expr(cmd, p, "height")?);
    for (e, n) in [(&l, "length"), (&w, "width"), (&h, "height")] {
        check_expr(s, e, Kind::Length, cmd, n)?;
    }
    // A box placed by its centre keeps that centre, so a later length, width or height grows it on
    // both sides (#14487).
    let (corner, centre) = (point_param(s, p, "corner", cmd)?, point_param(s, p, "center", cmd)?);
    // Both given: the corner is used, so a centre that is not the middle of that box would be
    // dropped without a word. Refused when the numbers can be read now.
    if let (Some(c), Some(m)) = (&corner, &centre)
        && let (Ok(c), Ok(m), Ok(l), Ok(w), Ok(h)) =
            (s.doc.eval_point(c), s.doc.eval_point(m), built_length(s, &l), built_length(s, &w), built_length(s, &h))
        && {
            let off = c + Vec3::new(l, w, h) * 0.5 - m;
            // The middle may differ by 1e-4 of the box's size along each axis (the sketch's own
            // point tolerance scaled by it), so a centre given to four decimals still places the
            // same box, and a long side's tolerance does not hide a displacement across a thin one.
            let beyond = |off: f64, side: f64| off.abs() > 1e-4 * side.abs().max(1e-9);
            beyond(off.x, l) || beyond(off.y, w) || beyond(off.z, h)
        }
    {
        return Err(bad(
            cmd,
            format!(
                "`corner` [{}, {}, {}] and `center` [{}, {}, {}] mm place different boxes (the middle of the box at `corner` is [{}, {}, {}]): give `corner` or `center`",
                c.x,
                c.y,
                c.z,
                m.x,
                m.y,
                m.z,
                c.x + l / 2.0,
                c.y + w / 2.0,
                c.z + h / 2.0
            ),
        ));
    }
    let (corner, centred) = match (corner, centre) {
        (Some(c), _) => (c, false),
        (None, Some(c)) => (c, true),
        _ => (point_expr(Vec3::ZERO), false),
    };
    let key = if centred { "center" } else { "corner" };
    let note = turned_point_note(s, p, key, &corner, off_quarter_turns, "length, width and height run along the component's own axes");
    add_primitive(s, p, FeatureKind::Box { corner, length: l, width: w, height: h, operation: operation(p, cmd)?, centred, turn: None }, note)
}

/// Add a primitive, with what [`turned_point_note`] says of its point in the reply's warning.
fn add_primitive(s: &mut Session, p: &Value, kind: FeatureKind, note: Option<String>) -> Result<Value> {
    let mut out = add_feature(s, p, kind)?;
    if let Some(note) = note {
        let warning = out.get("warning").and_then(Value::as_str).map_or_else(|| note.clone(), |w| format!("{w} {note}"));
        if let Some(reply) = out.as_object_mut() {
            reply.insert("warning".into(), Value::String(warning));
        }
    }
    Ok(out)
}

/// Whether a frame turns the world axes otherwise than by quarter turns: a box's sizes then can't
/// follow them (`Mapper::world_box`).
fn off_quarter_turns(frame: &solidcraft_doc::Mat) -> bool {
    let along_an_axis = |v: Vec3| [v.x, v.y, v.z].into_iter().any(|c| (c.abs() - 1.0).abs() <= 1e-9);
    ![Vec3::X, Vec3::Y, Vec3::Z].into_iter().all(|a| along_an_axis(solidcraft_doc::apply_vector(frame, a)))
}

/// Whether a frame turns any of the world axes.
fn turns(frame: &solidcraft_doc::Mat) -> bool {
    [Vec3::X, Vec3::Y, Vec3::Z].into_iter().any(|a| solidcraft_doc::apply_vector(frame, a).dist(a) > 1e-9)
}

/// Whether a frame turns the world's Z, where a cylinder or cone stands with no `axis` given.
fn turns_z(frame: &solidcraft_doc::Mat) -> bool {
    solidcraft_doc::apply_vector(frame, Vec3::Z).dist(Vec3::Z) > 1e-9
}

/// What a new primitive says when its point `key` came as a world point into a component `turned`
/// so that the rest of it (`along`) follows the component and not the world. A caller who meant
/// the component's own coordinates reads here where the point went. Said of a command asked for
/// directly only: one run by another command gets its point in the component's frame already.
fn turned_point_note(s: &Session, p: &Value, key: &str, point: &PointExpr, turned: fn(&solidcraft_doc::Mat) -> bool, along: &str) -> Option<String> {
    let frame = s.active_component_frame();
    if p.get(key).is_none_or(Value::is_null) || crate::frames::depth() != 1 || !crate::frames::mapped() || !turned(&frame) {
        return None;
    }
    let local = s.doc.eval_point(point).ok()?;
    let world = solidcraft_doc::apply_point(&frame, local);
    Some(format!(
        "the active component is turned: `{key}` was read as the world point [{}, {}, {}], which is [{}, {}, {}] in the component, and {along}.",
        coord(world.x),
        coord(world.y),
        coord(world.z),
        coord(local.x),
        coord(local.y),
        coord(local.z)
    ))
}

/// [`turned_point_note`] of a cylinder or a cone: only with no `axis`, as one given is a world
/// direction like the base, and with no `references`, which place the base themselves.
fn standing_note(s: &Session, p: &Value, base: &PointExpr) -> Option<String> {
    if ["axis", "references"].iter().any(|k| p.get(*k).is_some_and(|v| !v.is_null())) {
        return None;
    }
    turned_point_note(s, p, "base", base, turns_z, "with no `axis` given it stands along the component's own Z")
}

fn prim_cylinder(s: &mut Session, p: &Value) -> Result<Value> {
    super::extrude_component::construct(s, p, "solid.cylinder", prim_cylinder_body)
}

/// The cylinder `p` asks for, in the active component.
fn prim_cylinder_body(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.cylinder";
    let radius = radius_expr(s, p, cmd)?;
    let height = req_expr(cmd, p, "height")?;
    check_expr(s, &radius, Kind::Length, cmd, "radius")?;
    check_expr(s, &height, Kind::Length, cmd, "height")?;
    let base = point_param(s, p, "base", cmd)?.unwrap_or_else(|| point_expr(Vec3::ZERO));
    let (axis_exprs, axis) = axis_expr_param(s, p, cmd)?;
    let (base, references) = standing_references(s, p, cmd, base, axis)?;
    let note = standing_note(s, p, &base);
    add_primitive(s, p, FeatureKind::Cylinder { base, axis: axis_exprs, radius, height, operation: operation(p, cmd)?, references }, note)
}

fn prim_sphere(s: &mut Session, p: &Value) -> Result<Value> {
    super::extrude_component::construct(s, p, "solid.sphere", prim_sphere_body)
}

/// The sphere `p` asks for, in the active component.
fn prim_sphere_body(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.sphere";
    let radius = radius_expr(s, p, cmd)?;
    check_expr(s, &radius, Kind::Length, cmd, "radius")?;
    let center = point_param(s, p, "center", cmd)?.unwrap_or_else(|| point_expr(Vec3::ZERO));
    add_feature(s, p, FeatureKind::Sphere { center, radius, operation: operation(p, cmd)? })
}

fn prim_torus(s: &mut Session, p: &Value) -> Result<Value> {
    super::extrude_component::construct(s, p, "solid.torus", prim_torus_body)
}

/// The torus `p` asks for, in the active component.
fn prim_torus_body(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.torus";
    let (major, minor) = (req_expr(cmd, p, "major")?, req_expr(cmd, p, "minor")?);
    check_expr(s, &major, Kind::Length, cmd, "major")?;
    check_expr(s, &minor, Kind::Length, cmd, "minor")?;
    let center = point_param(s, p, "center", cmd)?.unwrap_or_else(|| point_expr(Vec3::ZERO));
    add_feature(s, p, FeatureKind::Torus { center, major, minor, operation: operation(p, cmd)? })
}

/// A wedge (#23228): a box from its corner whose face at y = `width` spans the given x and z
/// ranges.
fn prim_wedge(s: &mut Session, p: &Value) -> Result<Value> {
    super::extrude_component::construct(s, p, "solid.wedge", prim_wedge_body)
}

/// The wedge `p` asks for, in the active component.
fn prim_wedge_body(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.wedge";
    let corner = point_param(s, p, "corner", cmd)?.unwrap_or_else(|| point_expr(Vec3::ZERO));
    let size = |key: &str| -> Result<solidcraft_doc::Expr> {
        let e = req_expr(cmd, p, key)?;
        check_expr(s, &e, Kind::Length, cmd, key)?;
        Ok(e)
    };
    let note = turned_point_note(s, p, "corner", &corner, turns, "its sizes run along the component's own axes");
    let kind = FeatureKind::Wedge {
        corner,
        length: size("length")?,
        width: size("width")?,
        height: size("height")?,
        top_x_min: size("top_x_min")?,
        top_x_max: size("top_x_max")?,
        top_z_min: size("top_z_min")?,
        top_z_max: size("top_z_max")?,
        operation: operation(p, cmd)?,
        turn: None,
    };
    add_primitive(s, p, kind, note)
}

/// A cone or truncated cone (#5641), placed and sized like a cylinder, with the top circle's
/// radius (or diameter) besides; none is a full cone.
fn prim_cone(s: &mut Session, p: &Value) -> Result<Value> {
    super::extrude_component::construct(s, p, "solid.cone", prim_cone_body)
}

/// The cone `p` asks for, in the active component.
fn prim_cone_body(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.cone";
    let radius = radius_expr(s, p, cmd)?;
    radius_and_diameter_agree(s, p, cmd, ("top_radius", "top_diameter"))?;
    let top_radius = match (expr(p, "top_radius"), expr(p, "top_diameter")) {
        (Some(r), _) => r,
        (None, Some(d)) => {
            let [d] = length_operands(s, [(&d, &typed_length_unit(s))]);
            format!("({d}) / 2").into()
        }
        // Given but unreadable (a huge number, a list): refused, never a full cone instead.
        (None, None) if p.get("top_radius").is_some() || p.get("top_diameter").is_some() => {
            return Err(bad(cmd, "`top_radius` (or `top_diameter`) must be a length expression"));
        }
        (None, None) => "0".into(),
    };
    let height = req_expr(cmd, p, "height")?;
    for (e, n) in [(&radius, "radius"), (&top_radius, "top_radius"), (&height, "height")] {
        check_expr(s, e, Kind::Length, cmd, n)?;
    }
    let base = point_param(s, p, "base", cmd)?.unwrap_or_else(|| point_expr(Vec3::ZERO));
    let (axis_exprs, axis) = axis_expr_param(s, p, cmd)?;
    let (base, references) = standing_references(s, p, cmd, base, axis)?;
    let note = standing_note(s, p, &base);
    add_primitive(s, p, FeatureKind::Cone { base, axis: axis_exprs, radius, top_radius, height, operation: operation(p, cmd)?, references }, note)
}

/// A cylinder's (#6380) or a cone's (#24230) reference edges, as a Single hole's: the base centre
/// sits at their distances from straight edges of the face it stands on (or on a circle's centre),
/// and the returned base keeps where those put it.
fn standing_references(
    s: &Session,
    p: &Value,
    cmd: &str,
    base: solidcraft_doc::PointExpr,
    axis: Vec3,
) -> Result<(solidcraft_doc::PointExpr, Vec<solidcraft_doc::HoleReference>)> {
    let references = hole_reference_params(s, p, cmd)?;
    if references.is_empty() {
        return Ok((base, references));
    }
    let what = if cmd == "solid.cone" { "cone" } else { "cylinder" };
    let at = p
        .get("base")
        .and_then(vec3)
        .ok_or_else(|| bad(cmd, format!("`references` place a {what} by its `base` given as numbers, not length expressions")))?;
    Ok((point_expr(referenced_centre(s, cmd, &references, at, -axis)?), references))
}

/// What [`edge_points`] found: a point on each edge, in its body's frame, and the body the
/// feature keeps (`None`: each edge is looked up on its own).
pub(super) struct EdgePicks {
    pub(super) points: Vec<Vec3>,
    pub(super) body: Option<String>,
    /// The picks stored on their edge rather than where they were given ([`MovedPick`]).
    pub(super) moved: Vec<MovedPick>,
}

/// A pick outside its body's box, which [`edge_points`] stores on the edge it took. The stored
/// point reads as on the edge, so what the caller gave is kept here for the reply.
pub(super) struct MovedPick {
    /// Its place in `points`.
    at: usize,
    /// The point given, in the world.
    pick: Vec3,
    /// How far it was from the edge it took.
    distance: f64,
    /// The body's size, to judge the distance against.
    size: f64,
}

/// A body as a pick is looked up on: the model body, the name it is shown by, and the frame it
/// is placed by and its inverse.
struct PickRow {
    body: usize,
    name: String,
    frame: solidcraft_doc::Mat,
    inverse: solidcraft_doc::Mat,
}

/// What one body's edges near a pick are: the point in its frame, its distance from the pick on
/// the exact curves and the edge there, whether any edge within reach is not a seam, and the
/// edges within reach (curve-refined distance, seam, the direction leaving).
struct RowHit {
    row: usize,
    q: Vec3,
    d: f64,
    edge: Option<usize>,
    edge_like: bool,
    /// Each edge near the pick: how far, whether a seam, the way it leaves the pick when it
    /// ends there, and its index.
    near: Vec<(f64, bool, Option<Vec3>, usize)>,
}

/// How many bodies a refusal names before "and N more".
pub(crate) const NAMED_BODIES: usize = 8;

/// A body's size, its edges' polylines and which of them are seams.
type EdgeShape = (f64, Vec<Vec<Vec3>>, Vec<bool>, Option<std::sync::Arc<solidcraft_geom::Mesh>>);

/// How far a polyline is from `q`.
fn polyline_dist(points: &[Vec3], q: Vec3) -> f64 {
    points.windows(2).filter_map(|w| Some(q.dist_to_segment(*w.first()?, *w.get(1)?))).fold(f64::INFINITY, f64::min)
}

/// How far from an edge of a body this big a pick still means it.
pub(crate) fn edge_reach(size: f64) -> f64 {
    size * 0.05 + 1e-3
}

/// Edge references → points on the edges, each in the frame of the body it lies on.
///
/// A point is looked up where it was picked, on every placed body, shown or hidden: a part
/// whose edge is in the same place only in its own frame is not in the way, and two bodies
/// with an edge there make it ambiguous. The polylines short-list the edges; which body a pick
/// means is decided on the exact curves.
pub(super) fn edge_points(s: &Session, p: &Value, cmd: &str) -> Result<EdgePicks> {
    let a = p.get("edges").and_then(Value::as_array).ok_or_else(|| bad(cmd, "`edges` must be a list"))?;
    if a.is_empty() || a.len() > crate::schema::MAX_EDGE_PICKS {
        return Err(bad(cmd, crate::schema::edge_count_message(a.len())));
    }
    let verb = match cmd {
        "solid.chamfer" => "chamfer",
        "solid.dogbone" => "relieve",
        _ => "round",
    };
    // A fillet or chamfer with tangent propagation blends each picked edge's whole tangent chain,
    // so a pick where edges of one chain meet blends the same edges whichever of them it is
    // (#24659). A variable or spline radius runs from the picked edge on a closed chain, where
    // the edge does matter.
    let chained = matches!(cmd, "solid.fillet" | "solid.chamfer")
        && optional_flag(p, "tangent_chain", true, cmd)?
        && !matches!(str_(p, "type").map(str::to_ascii_lowercase).as_deref(), Some("variable" | "spline"));
    let st = s.model.state();
    // A picked point must lie on an edge (within the distance the kernel re-finds an edge from)
    // of the body the feature names, or of any body: a pick far from every edge would round
    // whichever edge is nearest (#783).
    let given = str_(p, "body");
    let named = given.and_then(|n| st.bodies.iter().position(|b| b.name == n));
    // A pick's own body is the feature's, which keeps one.
    let agrees = |i: usize| -> Result<usize> {
        match given {
            Some(g) if named != Some(i) => {
                let n = st.bodies.get(i).map_or("", |b| b.name.as_str());
                Err(bad(cmd, format!("an edge names `{n}`, but `body` is `{g}`: give one")))
            }
            _ => Ok(i),
        }
    };
    let identity = |i: usize, b: &solidcraft_doc::ModelBody| PickRow {
        body: i,
        name: b.name.clone(),
        frame: solidcraft_doc::IDENTITY,
        inverse: solidcraft_doc::IDENTITY,
    };
    // Mesh bodies have no edges to pick: rounding one is refused later, saying why.
    let local: Vec<PickRow> = st.bodies.iter().enumerate().filter(|(_, b)| !b.body.is_mesh()).map(|(i, b)| identity(i, b)).collect();
    let placed = crate::frames::placed(s);
    // Worked out for the first pick looked up where it was picked.
    let world: std::cell::OnceCell<Vec<PickRow>> = std::cell::OnceCell::new();
    let world_rows = || {
        world.get_or_init(|| {
            let index: std::collections::BTreeMap<&str, usize> = st.bodies.iter().enumerate().map(|(i, b)| (b.definition_name(), i)).collect();
            s.body_frames()
                .iter()
                .filter_map(|(name, own, frame)| {
                    let body = *index.get(own.as_str())?;
                    let inverse = solidcraft_doc::mat_inverse(frame)?;
                    (!st.bodies.get(body)?.body.is_mesh()).then(|| PickRow { body, name: name.clone(), frame: *frame, inverse })
                })
                .collect()
        })
    };
    // Per body, worked out once.
    let mut shapes: std::collections::BTreeMap<usize, EdgeShape> = std::collections::BTreeMap::new();
    let shape_of = |i: usize, shapes: &mut std::collections::BTreeMap<usize, EdgeShape>| {
        if shapes.contains_key(&i) {
            return;
        }
        let Some(b) = st.bodies.get(i) else { return };
        let size = b.body.size();
        // Use the display mesh (chord tolerance + DISPLAY_ANGLE) that viewport picking and the
        // Fillet/Chamfer dialogs read, so small curved blends keep their interior arc points.
        let m = b.mesh();
        let shape = if !m.edges.is_empty() || !m.triangles.is_empty() {
            // The display mesh flags seams (a smooth surface meeting itself, as down the side
            // of a cylinder) and edges where faces meet tangentially, neither of which is meant
            // by a pick.
            Some((
                size,
                Vec::new(),
                m.seams.iter().zip(&m.smooth_edges).map(|(s, t)| *s || *t).chain(m.seams.iter().skip(m.smooth_edges.len()).copied()).collect(),
                Some(m),
            ))
        } else {
            let tol = (size * 2e-3).max(1e-3);
            b.body.edge_polylines(tol).ok().map(|edges| (size, edges, Vec::new(), None))
        };
        if let Some(shape) = shape {
            shapes.insert(i, shape);
        }
    };
    let mut out = Vec::new();
    let mut moved = Vec::new();
    // Per pick: the body it was found on, where it was picked, and how far from that body's edge.
    let mut found: Vec<(usize, String, Vec3, Vec3, f64)> = Vec::new();
    let mut seen: Vec<Vec3> = Vec::new();
    // Per body named by a `{body, index}` pick, its edges' midpoints, listed on its first such pick
    // (where a failure to list them is still met) and kept for the rest.
    let mut mids: std::collections::BTreeMap<&str, Vec<Vec3>> = std::collections::BTreeMap::new();
    // Each body's whole-edge table, read once for this command: a table a held body could not
    // finish is not kept on the body ([`solidcraft_doc::ModelBody::running_on`]), and up to 1000
    // picks would each work it out again (#30729 review). Not kept past the command, so a later
    // one still reads the missing answers again.
    let mut running_on = std::collections::BTreeMap::new();
    for (entry, e) in a.iter().enumerate() {
        let pt = match edge_ref_form(e).map_err(|why| bad(cmd, why))? {
            EdgeRefForm::Point(pt) => pt,
            EdgeRefForm::Index { body, index } => {
                let idx = index as usize;
                let b = st.body(body).ok_or_else(|| bad(cmd, format!("no body `{body}`")))?;
                let listed = match mids.entry(body) {
                    std::collections::btree_map::Entry::Occupied(o) => o.into_mut(),
                    std::collections::btree_map::Entry::Vacant(v) => {
                        let tol = (b.body.size() * 2e-3).max(1e-3);
                        #[cfg(test)]
                        fillet_connected_rounds_tests::EDGE_LISTS.with(|n| n.set(n.get() + 1));
                        v.insert(b.body.edges(tol)?.into_iter().map(|edge| edge.mid).collect())
                    }
                };
                let mid = *listed.get(idx).ok_or_else(|| bad(cmd, format!("{body} has no edge {idx}")))?;
                if let Some(i) = st.bodies.iter().position(|m| m.name == b.name) {
                    found.push((agrees(i)?, b.name.clone(), mid, mid, 0.0));
                }
                out.push(mid);
                continue;
            }
        };
        // The nth pick seen at this point is the nth remembered there.
        let nth = seen.iter().filter(|q| **q == pt).count();
        seen.push(pt);
        let picked = crate::frames::picked_world(pt, nth).filter(|_| placed);
        let shown = picked.unwrap_or(pt);
        let own = match e.get("body").and_then(Value::as_str) {
            Some(n) => Some(agrees(st.bodies.iter().position(|b| b.name == n).ok_or_else(|| bad(cmd, format!("no body `{n}`")))?)?),
            None => named,
        };
        // Named: on that body only, in its frame. Else where it was picked, on every placed body;
        // a command run by another without the world point, or a design with no placement to look
        // through, sees the bodies in their own frames.
        let (w, rows): (Vec3, Vec<&PickRow>) = match (own, picked) {
            (Some(i), _) => (pt, local.iter().filter(|r| r.body == i).collect()),
            (None, Some(w)) if !world_rows().is_empty() => (w, world_rows().iter().collect()),
            _ => (pt, local.iter().collect()),
        };
        let q_of = |r: &PickRow| {
            let q = solidcraft_doc::apply_point(&r.inverse, w);
            (q.x.is_finite() && q.y.is_finite() && q.z.is_finite()).then_some(q)
        };
        // Only bodies whose box (grown by the reach) holds the pick: an edge lies in its body's box.
        let culled: Vec<(usize, Vec3)> = rows
            .iter()
            .enumerate()
            .filter_map(|(k, r)| {
                let b = st.bodies.get(r.body)?;
                let q = q_of(r)?;
                b.outline_bounds().inflated(edge_reach(b.body.size())).contains(q).then_some((k, q))
            })
            .collect();
        for (k, _) in &culled {
            if let Some(r) = rows.get(*k) {
                shape_of(r.body, &mut shapes);
            }
        }
        let mut hits: Vec<RowHit> = Vec::new();
        for (k, q) in culled {
            let Some(r) = rows.get(k) else { continue };
            let (Some((size, listed, seams, mesh)), Some(b)) = (shapes.get(&r.body), st.bodies.get(r.body)) else { continue };
            // The display mesh's polylines, else the body's own edge list.
            let edges = mesh.as_ref().map_or(listed, |m| &m.edges);
            let chord = (size * 2e-3).max(1e-3);
            let mut near = Vec::new();
            let mut candidates = Vec::new();
            for (i, points) in edges.iter().enumerate() {
                let d = polyline_dist(points, q);
                if d <= edge_reach(*size) {
                    // Where two faces meet tangentially (a flat wall running into a round one)
                    // there is nothing to blend, so nobody means the edge by the pick (#12215).
                    // Decided only for the edges near the pick: it reads the faces' normals.
                    let seam =
                        seams.get(i).copied().unwrap_or(false) || mesh.as_ref().is_some_and(|m| m.tangent_join(i, solidcraft_geom::TANGENT_CHAIN));
                    near.push((i, d, seam, leaving(points, q)));
                    candidates.push((i, d, seam));
                }
            }
            if near.is_empty() {
                continue;
            }
            // Seams count only where nothing else is near.
            let edge_like = candidates.iter().any(|(_, _, seam)| !seam);
            let candidates: Vec<(usize, f64)> = candidates.into_iter().filter(|(_, _, seam)| !edge_like || !seam).map(|(i, d, _)| (i, d)).collect();
            let near_poly = near.iter().map(|(_, d, ..)| *d).fold(f64::INFINITY, f64::min);
            let polyline = candidates.iter().map(|(_, d)| *d).fold(f64::INFINITY, f64::min);
            let foot_limit = if polyline.is_finite() { polyline.max(near_poly) } else { near_poly } + 2.0 * chord + 1e-3;
            let mut foots: std::collections::BTreeMap<usize, (f64, Vec3)> = std::collections::BTreeMap::new();
            for &(i, d, ..) in &near {
                if d <= foot_limit
                    && let Some(foot) = edge_foot(&b.body, i, q)
                {
                    foots.insert(i, foot);
                }
            }
            // Refine near-pick distances to the exact curves so a small or shallow curved edge
            // isn't tied with an adjacent tangent edge by chord sag.
            let near = near.into_iter().map(|(i, d, seam, dir)| (foots.get(&i).map_or(d, |(exact, _)| *exact), seam, dir, i)).collect();
            let (d, edge) = candidates
                .iter()
                .filter(|(_, d)| *d <= polyline + 2.0 * chord)
                .map(|(i, d)| (foots.get(i).map_or(*d, |(_, foot)| solidcraft_doc::apply_point(&r.frame, *foot).dist(w)), *i))
                .fold((f64::INFINITY, None), |best, (d, i)| if d < best.0 { (d, Some(i)) } else { best });
            hits.push(RowHit { row: k, q, d, edge, edge_like, near });
        }
        if hits.is_empty() {
            if rows.is_empty() {
                out.push(pt);
                continue;
            }
            // How far the nearest edge is, on every body the pick was looked up on.
            let mut nearest = f64::INFINITY;
            for r in &rows {
                let Some(q) = q_of(r) else { continue };
                shape_of(r.body, &mut shapes);
                let Some((_, listed, _, mesh)) = shapes.get(&r.body) else { continue };
                let edges = mesh.as_ref().map_or(listed, |m| &m.edges);
                nearest = edges.iter().map(|points| polyline_dist(points, q)).fold(nearest, f64::min);
            }
            let far = if nearest.is_finite() { format!("the nearest edge is {nearest:.3} mm away") } else { "there is no edge".to_string() };
            // In a long list, which entry it is (#26245): the point alone leaves it to be found.
            let which = if a.len() > 1 { format!("edge pick {} of {}: ", entry + 1, a.len()) } else { String::new() };
            return Err(bad(cmd, format!("{which}no edge at [{}, {}, {}]: {far}", shown.x, shown.y, shown.z)));
        }
        // A body with only a seam there has no edge to blend, where another body has one.
        if hits.iter().any(|h| h.edge_like) {
            hits.retain(|h| h.edge_like);
        }
        // Bodies with an edge as near as the nearest one's: the pick is on both. A pick off its
        // curve by e widens the window to about 2e. The same body placed twice, at the same
        // edge or point of its frame, is one edge.
        let d_min = hits.iter().map(|h| h.d).fold(f64::INFINITY, f64::min);
        let mut groups: Vec<&RowHit> = Vec::new();
        for h in hits.iter().filter(|h| h.d <= 2.0 * d_min + 1e-3) {
            let Some(r) = rows.get(h.row) else { continue };
            let size = shapes.get(&r.body).map_or(1.0, |(size, _, _, _)| *size);
            let same = |g: &&RowHit| {
                rows.get(g.row).is_some_and(|o| o.body == r.body) && ((g.edge.is_some() && g.edge == h.edge) || g.q.dist(h.q) <= 1e-6 * size.max(1.0))
            };
            if !groups.iter().any(same) {
                groups.push(h);
            }
        }
        if groups.len() > 1 {
            let names: Vec<String> = groups.iter().filter_map(|g| rows.get(g.row).map(|r| r.name.clone())).collect();
            let hidden: String = names.iter().filter(|n| !s.body_visible(n)).map(|n| format!(" ({n} is hidden)")).collect();
            return Err(bad(
                cmd,
                format!(
                    "[{}, {}, {}] lies on edges of {} bodies, {}: name the one to {verb} with `body`{hidden}",
                    shown.x,
                    shown.y,
                    shown.z,
                    names.len(),
                    and_list(&names, NAMED_BODIES)
                ),
            ));
        }
        let Some(hit) = hits.iter().filter(|h| h.d <= d_min).chain(hits.iter()).next() else { continue };
        let Some(row) = rows.get(hit.row) else { continue };
        // A point where several edges meet (a corner) is ambiguous: the kernel would round one of
        // them, picked silently (#5173). Edges that carry straight on through the point (the two
        // halves of a circle) are one edge to whoever picked it, and seams and tangent joins don't
        // count. Directions come from the polylines' end chords, which lean off a curve's
        // tangent: within about 45° of opposite counts as carrying on (edges at a real corner are
        // far from opposite). The pieces a seam splits one edge into are one edge, decided from
        // the exact record ([`solidcraft_doc::ModelBody::whole_edge`]): on a large body a short
        // piece is a single chord, which can lean far from the curve's tangent (#24659).
        let nearest = hit.near.iter().map(|(d, ..)| *d).fold(f64::INFINITY, f64::min);
        let mut meeting: Vec<(usize, Option<Vec3>)> = Vec::new();
        let mut wholes: Vec<Vec<usize>> = Vec::new();
        for (_, _, dir, i) in hit.near.iter().filter(|(d, seam, ..)| !seam && *d <= nearest + 1e-3) {
            if wholes.iter().any(|w| w.contains(i)) {
                continue;
            }
            wholes.push(
                st.bodies.get(row.body).map_or_else(|| vec![*i], |b| running_on.entry(row.body).or_insert_with(|| b.running_on()).whole_edge(*i)),
            );
            meeting.push((*i, *dir));
        }
        // How many edges leave the point, two that carry straight on counted as one.
        let chains_leaving = |meeting: &[(usize, Option<Vec3>)]| {
            let mut left: Vec<Option<Vec3>> = meeting.iter().map(|(_, dir)| *dir).collect();
            let mut chains = 0usize;
            while let Some(dir) = left.pop() {
                chains += 1;
                if let Some(dir) = dir
                    && let Some(j) = left.iter().position(|o| o.is_some_and(|other| other.dot(dir) < -0.7))
                {
                    left.swap_remove(j);
                }
            }
            chains
        };
        let mut chains = chains_leaving(&meeting);
        // The display mesh told the tangent joins by its facets' normals, which a face a fraction
        // of a micrometre wide does not give: ask the exact faces before refusing (#33718).
        if chains > 1
            && let Some(b) = st.bodies.get(row.body)
        {
            let edges: Vec<usize> = meeting.iter().map(|(i, _)| *i).collect();
            let smooth = b.smooth_edges(&edges, |i| solidcraft_kernel::edge_middle(&b.body, i).ok().flatten().unwrap_or(hit.q)).unwrap_or_default();
            if smooth.contains(&true) && smooth.contains(&false) {
                let mut sharp = smooth.iter().map(|s| !s);
                meeting.retain(|_| sharp.next().unwrap_or(true));
                let mut sharp = smooth.iter().map(|s| !s);
                wholes.retain(|_| sharp.next().unwrap_or(true));
                chains = chains_leaving(&meeting);
            }
        }
        // Edges of one tangent chain meeting there, the chain rounded whole, are one pick: as where
        // a sliver edge a fraction of a micrometre long sits in a spline rim, its middle (all an
        // app can record for it) within the pick's reach of both its ends (T-4536).
        let in_one_chain = || st.bodies.get(row.body).is_some_and(|b| one_tangent_chain(b, hit.q, &wholes.concat()));
        if chains > 1 && !(chained && in_one_chain()) {
            return Err(bad(cmd, format!("[{}, {}, {}] {}", shown.x, shown.y, shown.z, tied_edges(chains, nearest))));
        }
        // Store the accepted edge point, not the nearby cursor position. In particular a
        // cursor outside the body's box must not make its freshly captured name untrusted.
        // Preserve in-bounds points bit for bit, as for index picks. Re-projecting a point
        // already on a curve can shift it by the numerical search's last bits.
        // Only a single, verified named edge may move an out-of-bounds pick.
        let point = st
            .bodies
            .get(row.body)
            .and_then(|b| {
                if b.outline_bounds().contains(hit.q) {
                    return None;
                }
                let edge = hit.edge.filter(|_| chains == 1)?;
                let (_, foot) = edge_foot(&b.body, edge, hit.q)?;
                let names = solidcraft_doc::naming::edge_names(b);
                let name = names.get(edge)?;
                let resolved = solidcraft_doc::naming::locate_edge(b, name, foot).ok()?;
                (resolved.edge == edge && resolved.verified && resolved.on_point).then_some(foot)
            })
            .unwrap_or(hit.q);
        // The ghost window comes from the cursor distance, so test that same cursor.
        found.push((row.body, row.name.clone(), hit.q, shown, hit.d));
        if point != hit.q {
            let size = st.bodies.get(row.body).map_or(0.0, |b| b.body.size());
            moved.push(MovedPick { at: out.len(), pick: shown, distance: hit.d, size });
        }
        out.push(point);
    }
    if given.is_some() {
        return Ok(EdgePicks { points: out, body: given.map(str::to_string), moved });
    }
    let mut bodies: Vec<(usize, String)> = Vec::new();
    for (i, name, ..) in &found {
        if !bodies.iter().any(|(b, _)| b == i) {
            bodies.push((*i, name.clone()));
        }
    }
    let body = match bodies.as_slice() {
        // One body of several: the feature keeps it, so the model never looks the edges up on
        // another body that has one in the same place in its own frame.
        [(i, _)] => st.bodies.get(*i).filter(|_| local.len() > 1).map(|b| b.name.clone()),
        [] => None,
        _ => {
            // Several: each edge is looked up on its own when the model is built, on whichever
            // body has an edge there in its own frame, so another body's edge there is refused.
            for (i, _, q, shown, d) in &found {
                for other in local.iter().filter(|r| r.body != *i) {
                    let Some(b) = st.bodies.get(other.body) else { continue };
                    let reach = edge_reach(b.body.size());
                    if !b.outline_bounds().inflated(reach).contains(*q) {
                        continue;
                    }
                    shape_of(other.body, &mut shapes);
                    let Some((size, listed, seams, mesh)) = shapes.get(&other.body) else { continue };
                    let edges = mesh.as_ref().map_or(listed, |m| &m.edges);
                    // The exact curve is no nearer than the polyline less its chord tolerance.
                    let chord = (size * 2e-3).max(1e-3);
                    let ghost = edges.iter().enumerate().filter(|(k, _)| !seams.get(*k).copied().unwrap_or(false)).any(|(k, points)| {
                        let poly = polyline_dist(points, *q);
                        poly <= reach && poly - chord <= 2.0 * d + 1e-3 && edge_foot(&b.body, k, *q).map_or(poly, |(d, _)| d) <= 2.0 * d + 1e-3
                    });
                    if ghost {
                        let names: Vec<String> = bodies.iter().map(|(_, n)| n.clone()).collect();
                        return Err(bad(
                            cmd,
                            format!(
                                "the picks lie on {} bodies, {}, and at [{}, {}, {}] {} has an edge in the same place in its own component: {verb} each body in a command of its own, naming it with `body`",
                                names.len(),
                                and_list(&names, NAMED_BODIES),
                                shown.x,
                                shown.y,
                                shown.z,
                                b.name
                            ),
                        ));
                    }
                }
            }
            None
        }
    };
    Ok(EdgePicks { points: out, body, moved })
}

/// Put back into a new fillet's or chamfer's reply what the stored points no longer say of the
/// picks [`edge_points`] moved onto their edge: where each was given, how far off it was, and the
/// warning of one that far from its edge ([`off_edge_warning`]). Without it, a point given well
/// outside its body takes the nearest edge and the reply reads as if it had been on it.
fn tell_moved_picks(reply: &mut Value, moved: &[MovedPick], picked: usize) {
    let mut far = Vec::new();
    // The reply lists the picks in the order stored; one short of them could not be matched.
    let Some(list) = reply.get_mut("picks").and_then(Value::as_array_mut).filter(|l| l.len() == picked) else { return };
    for m in moved {
        let Some(entry) = list.get_mut(m.at).and_then(Value::as_object_mut) else { continue };
        entry.insert("pick".into(), serde_json::json!([m.pick.x, m.pick.y, m.pick.z]));
        entry.insert("distance".into(), serde_json::json!(m.distance));
        far.push(solidcraft_doc::BlendPick {
            pick: m.pick,
            body: entry.get("body").and_then(Value::as_str).unwrap_or_default().to_string(),
            edge: entry.get("edge").and_then(Value::as_str).unwrap_or_default().to_string(),
            index: entry.get("index").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok()).unwrap_or_default(),
            distance: Some(m.distance),
            size: m.size,
        });
    }
    let Some(note) = off_edge_warning(&far) else { return };
    let warning = reply.get("warning").and_then(Value::as_str).map_or_else(|| note.clone(), |w| format!("{w} {note}"));
    if let Some(reply) = reply.as_object_mut() {
        reply.insert("warning".into(), Value::String(warning));
    }
}

/// Whether edges `meeting` of `b`, which meet at `at`, all lie on one tangent chain, the one a
/// fillet or chamfer with tangent propagation blends whole
/// ([`solidcraft_doc::ModelBody::blend_chain`]). The chain is walked from the exact middle of the
/// edge whose middle lies farthest from `at`: inside that edge, clear of the vertex they share.
fn one_tangent_chain(b: &solidcraft_doc::ModelBody, at: Vec3, meeting: &[usize]) -> bool {
    if meeting.len() < 2 {
        return false;
    }
    let Some((_, seed, from)) = meeting
        .iter()
        .filter_map(|&i| solidcraft_kernel::edge_middle(&b.body, i).ok().flatten().map(|p| (p.dist(at), i, p)))
        .max_by(|a, b| a.0.total_cmp(&b.0))
    else {
        return false;
    };
    let chain = b.blend_chain(seed, from);
    meeting.iter().all(|i| chain.contains(i))
}

/// "A", "A and B", "A, B and C", and past `most` names "A, B and 3 more".
pub(crate) fn and_list(names: &[String], most: usize) -> String {
    let mut shown: Vec<String> = names.iter().take(most).cloned().collect();
    if names.len() > most {
        shown.push(format!("{} more", names.len() - most));
    }
    match shown.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        Some((last, _)) => last.clone(),
        None => String::new(),
    }
}

/// The distance from `q` to edge `index` of `body` on its exact curve, and the point there:
/// samples, then a golden-section search between the best one's neighbours.
pub(crate) fn edge_foot(body: &solidcraft_kernel::Body, index: usize, q: Vec3) -> Option<(f64, Vec3)> {
    curve_foot(&body.edge_curve(index)?, q).map(|(d, foot, _)| (d, foot))
}

/// [`edge_foot`] on an edge's curve `c`, with the parameter of the point.
pub(super) fn curve_foot(c: &solidcraft_kernel::EdgeCurve, q: Vec3) -> Option<(f64, Vec3, f64)> {
    const SAMPLES: usize = 32;
    const STEPS: usize = 40;
    let [t0, t1] = c.interval();
    if !(t0.is_finite() && t1.is_finite()) {
        return None;
    }
    let at = |t: f64| c.point(t).map(|p| p.dist(q)).filter(|d| d.is_finite());
    let step = (t1 - t0) / SAMPLES as f64;
    let (k, _) = (0..=SAMPLES).filter_map(|k| Some((k, at(t0 + step * k as f64)?))).min_by(|a, b| a.1.total_cmp(&b.1))?;
    let (mut lo, mut hi) = (t0 + step * k.saturating_sub(1) as f64, t0 + step * (k + 1).min(SAMPLES) as f64);
    let ratio = (5.0_f64.sqrt() - 1.0) / 2.0;
    for _ in 0..STEPS {
        let (a, b) = (hi - ratio * (hi - lo), lo + ratio * (hi - lo));
        if at(a).unwrap_or(f64::INFINITY) <= at(b).unwrap_or(f64::INFINITY) {
            hi = b;
        } else {
            lo = a;
        }
    }
    let t = (lo + hi) / 2.0;
    let foot = c.point(t)?;
    let d = foot.dist(q);
    d.is_finite().then_some((d, foot, t))
}

/// What a pick is refused with when `chains` edges are as near to it as each other, `nearest` mm
/// away. Edges meet at a point they share. A pick off them all is only as near to each, and they
/// need not meet anywhere: the two edges of a thin wall, picked from between them (#12906). The
/// refusal then says how far they are.
fn tied_edges(chains: usize, nearest: f64) -> String {
    if nearest > 1e-3 {
        format!("is equally near {chains} edges, {nearest:.3} mm from each: give a point on one of them, such as its midpoint")
    } else {
        format!("is where {chains} edges meet: give a point along one edge, such as its midpoint")
    }
}

/// The direction an edge's polyline leaves `pt` in, when `pt` is one of its ends; `None` when
/// the edge runs on through `pt`.
fn leaving(points: &[Vec3], pt: Vec3) -> Option<Vec3> {
    let (first, last) = (points.first()?, points.last()?);
    if first.dist(pt) <= 1e-3 {
        (*points.get(1)? - *first).normalized()
    } else if last.dist(pt) <= 1e-3 {
        (*points.get(points.len().checked_sub(2)?)? - *last).normalized()
    } else {
        None
    }
}

/// An edge reference as given, before it is looked up: see [`edge_points`].
pub(crate) enum EdgeRefForm<'a> {
    Point(Vec3),
    Index { body: &'a str, index: u64 },
}

/// What [`edge_points`] reads one edge as, without the design: a point on it (`[x, y, z]` or
/// `{point}`), else `{body, index}`.
pub(crate) fn edge_ref_form(e: &Value) -> std::result::Result<EdgeRefForm<'_>, &'static str> {
    if let Some(pt) = vec3(e).or_else(|| e.get("point").and_then(vec3)) {
        return Ok(EdgeRefForm::Point(pt));
    }
    let body = e.get("body").and_then(Value::as_str).ok_or("an edge is a point [x,y,z], {point} or {body, index}")?;
    let index = e.get("index").and_then(Value::as_u64).ok_or("edge `index` must be a number")?;
    Ok(EdgeRefForm::Index { body, index })
}

/// Press Pull: a face moves along its normal (an extrude that joins outward or cuts inward); a
/// fillet's or chamfer's face changes that feature's size; an edge is rounded (a fillet).
fn press_pull(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.press_pull";
    let distance = req_expr(cmd, p, "distance")?;
    if p.get("edges").is_some() {
        let mut q = json!({"edges": p.get("edges"), "radius": distance});
        if let Some(body) = p.get("body").filter(|b| b.is_string()) {
            q["body"] = body.clone();
        }
        return fillet(s, &q);
    }
    let face = p.get("face").ok_or_else(|| bad(cmd, "needs `face` or `edges`"))?;
    // Read as the extrude below reads it: a unit-less number in a formula is in the design's
    // units, so `=1-w` pulls out in an inch design with `w` = 10 mm.
    let d = typed(&distance)
        .and_then(|()| solidcraft_doc::Document::eval_as_features(&s.doc.evaluation_values(), &distance, Kind::Length))
        .map_err(|e| bad(cmd, format!("distance: {e}")))?;
    if d.abs() < 1e-9 {
        return Err(bad(cmd, "the distance must not be zero"));
    }
    // Match the frame mapper's precedence so the face point and body name stay together across
    // blend-edit, curved-face offset, and planar-face extrude dispatch.
    let target_body = p.get("body").or_else(|| p.get("face_body")).and_then(Value::as_str);
    // A fillet's or chamfer's face: its size changes by the distance (the feature is edited). A
    // chamfer's face is flat, so this is asked before whether the face is planar (#4986).
    if let Some(fp) = vec3(face) {
        let name = {
            let st = s.model.state();
            match target_body {
                Some(body) => st.body(body).and_then(|b| solidcraft_doc::naming::face_name_at_body(b, fp)).unwrap_or_default(),
                None => solidcraft_doc::naming::face_names_at(&st, &[fp]).into_iter().next().unwrap_or_default(),
            }
        };
        let fid = solidcraft_doc::persistent_name::made_by(&name);
        if solidcraft_doc::persistent_name::is_blend(&name) {
            let f = fid.and_then(|id| s.doc.feature(id)).cloned().ok_or_else(|| bad(cmd, "the blend's feature is gone"))?;
            let (key, old) = match &f.kind {
                FeatureKind::Fillet { style: solidcraft_doc::FilletStyle::FullRound, .. } => {
                    return Err(bad(cmd, "the sides set the radius of a full round. Edit the distance between them instead"));
                }
                FeatureKind::Fillet { radius, .. } => ("radius", radius.clone()),
                FeatureKind::Chamfer { distance, .. } | FeatureKind::VertexChamfer { distance, .. } => ("distance", distance.clone()),
                _ => return Err(bad(cmd, "that face is not a fillet's or a chamfer's")),
            };
            // A bare number stored in the feature is millimetres; the distance's, the design's units.
            // The stored one says so here: beside a unit-less formula `length_operands` writes no
            // unit, and an inch design would read a stored 4 as 4 in.
            let grown = |s: &Session, old: &Expr| {
                let old = if solidcraft_doc::expr::is_bare_number(old) && typed_length_unit(s) != "mm" {
                    Expr::new(format!("{} mm", solidcraft_doc::expr::without_formula_marker(old).trim()))
                } else {
                    old.clone()
                };
                let [old, more] = length_operands(s, [(&old, "mm"), (&distance, &typed_length_unit(s))]);
                format!("({old}) + ({more})")
            };
            // A blend with a size per edge is built from those: only the pressed face's one changes.
            // `radius` or `distance` stays the first edge's, except where faces are picked too: their
            // edges are the size it gives.
            let mut set = json!({});
            let new = match &f.kind {
                FeatureKind::Fillet { edge_radii: own, .. } | FeatureKind::Chamfer { edge_distances: own, .. } if !own.is_empty() => {
                    let mut radii = own.clone();
                    let pressed = {
                        let st = s.model.state();
                        st.bodies
                            .iter()
                            .filter(|b| target_body.is_none_or(|t| b.name == t))
                            .filter(|b| solidcraft_doc::naming::face_name_at_body(b, fp).as_deref() == Some(name.as_str()))
                            .find_map(|b| solidcraft_doc::naming::blend_face_pick(b, fp, &f.edge_names, key == "distance"))
                    };
                    let Some((i, radius)) = pressed.and_then(|i| Some((i, radii.get_mut(i)?))) else {
                        return Err(bad(
                            cmd,
                            if key == "distance" {
                                "which edge's bevel this is cannot be told: change the chamfer's distances in the chamfer itself"
                            } else {
                                "which edge's round this is cannot be told: change the fillet's radii in the fillet itself"
                            },
                        ));
                    };
                    let new = grown(s, radius);
                    *radius = Expr::new(new.clone());
                    set[if key == "distance" { "edge_distances" } else { "edge_radii" }] = json!(radii);
                    let on_faces = matches!(&f.kind, FeatureKind::Fillet { faces, .. } | FeatureKind::Chamfer { faces, .. } if !faces.is_empty());
                    if i == 0 && !on_faces {
                        set[key] = json!(new);
                    }
                    new
                }
                _ => {
                    let new = grown(s, &old);
                    set[key] = json!(new);
                    new
                }
            };
            // A vertex chamfer's own distances along its other edges: its face moves with all three.
            if let FeatureKind::VertexChamfer { distance2, distance3, .. } = &f.kind {
                for (key, old) in [("distance2", distance2), ("distance3", distance3)] {
                    if let Some(old) = old {
                        set[key] = json!(grown(s, old));
                    }
                }
            }
            let r = super::find_command("timeline.edit").ok_or_else(|| bad(cmd, "timeline.edit"))?;
            let out = (r.run)(s, &json!({"feature": f.id, "set": set}))?;
            return Ok(json!({"feature": f.id, "edited": f.name, key: new, "recomputed": out.get("recomputed"), "restored": out.get("restored")}));
        }
        // Another curved face moves along its normal.
        if super::face::face_is_planar(s, fp, target_body) == Some(false) {
            let r = super::find_command("solid.offset_face").ok_or_else(|| bad(cmd, "solid.offset_face"))?;
            let mut q = json!({"faces": [face], "distance": distance});
            // The face's body, when given, goes along: found by point alone, a face inside another
            // part's box (a screw bore in a housing) can be looked for on that part instead.
            if let Some(body) = target_body {
                q["body"] = json!(body);
            }
            return (r.run)(s, &q);
        }
    }
    // Pushed in: the extrude cuts the other way by as much (a bare number stays one, so it keeps
    // being read as a bare number typed into the extrude). The number is read as an expression
    // reads it: `-2,5`, `-2 1/2` and `=-2.5` are bare numbers too, which Rust's parser refuses.
    // A formula's `=` (`=-w`, #4681) is read only at the start, so it stays out of `-(…)`.
    let read = solidcraft_doc::expr::eval_with(&distance, &|name| Err(solidcraft_doc::DocError::Expr(format!("unknown parameter `{name}`"))));
    let flipped = match read {
        Ok(v) if solidcraft_doc::expr::is_bare_number(&distance) => Expr::new(format!("{}", -v.v)),
        _ => Expr::new(format!("-({})", distance.trim_start().strip_prefix('=').unwrap_or(distance.as_str()))),
    };
    let (dist, dir, op) = if d > 0.0 { (distance, "positive", "join") } else { (flipped, "negative", "cut") };
    let mut q = json!({"face": face, "distance": dist, "direction": dir, "operation": op});
    if let Some(body) = target_body {
        q["face_body"] = json!(body);
        q["targets"] = json!([body]);
    }
    extrude(s, &q).map_err(|error| match error {
        EngineError::BadParams { msg, .. } => bad(cmd, msg),
        other => other,
    })
}

/// Adjacent faces save their common edges. Across a chamfer, the restored
/// edge does not yet exist, so save its supports and the bevel to heal.
fn between_face_picks(s: &Session, p: &Value, cmd: &str) -> Result<(EdgePicks, Vec<Vec3>)> {
    let Some([first, second]) = p.get("between_faces").and_then(Value::as_array).map(Vec::as_slice) else {
        return Err(bad(cmd, "`between_faces` needs two faces on one solid"));
    };
    if p.get("faces").is_some() || p.get("edges").is_some() || p.get("edge_radii").is_some() {
        return Err(bad(cmd, "give `between_faces` without `faces`, `edges` or `edge_radii`"));
    }
    if bool_(p, "tangent_chain") == Some(true) {
        return Err(bad(cmd, "turn off `tangent_chain` for `between_faces`"));
    }
    let st = s.model.state();
    let body = str_(p, "body");
    let resolve = |value: &Value, nth: usize| -> Result<(&solidcraft_doc::ModelBody, usize)> {
        match super::face::face_ref_form(value).map_err(|why| bad(cmd, why))? {
            super::face::FaceRefForm::Name(name) => {
                let hit = solidcraft_doc::naming::locate_one(&st, body, name).map_err(|why| bad(cmd, why))?;
                let b = st.bodies.get(hit.body).ok_or_else(|| bad(cmd, format!("no face is named `{name}`")))?;
                Ok((b, hit.face))
            }
            super::face::FaceRefForm::Point(point) => {
                let names = body.map_or_else(|| super::face::bodies_on_boundary_nth(&st, point, nth), |n| vec![n.to_string()]);
                let [name] = names.as_slice() else {
                    return Err(bad(cmd, "pick inside a face on one solid or give `body`"));
                };
                let b = st.body(name).ok_or_else(|| bad(cmd, format!("no body `{name}`")))?;
                let held = solidcraft_doc::appearance::faces_within(b, point, b.body.tolerance());
                let &[face] = held.as_slice() else {
                    return Err(bad(cmd, solidcraft_doc::appearance::one_face_problem(name, point, &held)));
                };
                Ok((b, face))
            }
        }
    };
    let (b, a) = resolve(first, 0)?;
    let (other, c) = resolve(second, usize::from(first == second))?;
    if b.name != other.name || b.body.is_surface() || b.body.is_mesh() {
        return Err(bad(cmd, "`between_faces` needs two faces on one solid"));
    }
    if a == c {
        return Err(bad(cmd, "pick two different faces"));
    }
    let mut picks = EdgePicks { points: Vec::new(), body: Some(b.name.clone()), moved: Vec::new() };
    for edge in b.shared_edges(a, c) {
        if picks.points.len() >= 1000 {
            return Err(bad(cmd, "the faces share more than 1000 edges"));
        }
        let mid = solidcraft_kernel::edge_middle(&b.body, edge)?.ok_or_else(|| bad(cmd, "cannot locate the middle of a shared edge"))?;
        picks.points.push(mid);
    }
    if !picks.points.is_empty() {
        return Ok((picks, Vec::new()));
    }
    let strip =
        b.chamfer_between(&s.doc, a, c).ok_or_else(|| bad(cmd, "the two faces must share an edge or bound one straight chamfer on planar faces"))?;
    let names = solidcraft_doc::naming::face_names(b);
    let mut faces = Vec::new();
    for index in [a, c, strip] {
        let name = names.get(index).ok_or_else(|| bad(cmd, "missing face name on the chamfer"))?;
        let point = solidcraft_doc::naming::named_face_point(&st, Some(&b.name), name).map_err(|why| bad(cmd, why))?;
        if solidcraft_doc::appearance::faces_within(b, point, b.body.tolerance()) != [index] {
            return Err(bad(cmd, "could not identify the chamfer and both support faces uniquely"));
        }
        faces.push(point);
    }
    Ok((picks, faces))
}

fn fillet(s: &mut Session, p: &Value) -> Result<Value> {
    after_feature(s, p, "solid.fillet", fillet_at_marker)
}

/// `after`: make the feature `make` makes right after that feature in the timeline, with its
/// picks read on the model as it was there, and the history marker after the same features as
/// before. The command runs with the marker put right after that feature, which every pick path
/// reads, and then puts the marker back: the session's one snapshot keeps it one undo step. A
/// later feature that worked and now fails refuses the command, which leaves the design as it
/// was, unless `allow_errors` is true: then `broken` lists them, as `timeline.reorder` does.
fn after_feature(s: &mut Session, p: &Value, cmd: &str, make: fn(&mut Session, &Value) -> Result<Value>) -> Result<Value> {
    let allow = match p.get("allow_errors") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(allow)) => Some(*allow),
        Some(_) => return Err(bad(cmd, "`allow_errors` must be true or false")),
    };
    let after = match p.get("after") {
        None | Some(Value::Null) if allow.is_some() => return Err(bad(cmd, "`allow_errors` goes with `after`")),
        None | Some(Value::Null) => return make(s, p),
        Some(v @ (Value::Number(_) | Value::String(_))) => v,
        Some(_) => return Err(bad(cmd, "`after` must be a feature id or name")),
    };
    // Edit Feature builds the feature where it already is.
    if s.redefining.is_some() || s.construct_only {
        return Err(bad(cmd, "`after` places a new feature; the feature being edited stays where it is"));
    }
    let id = super::edit::feature_id(s, Some(after), cmd)?;
    let index = s.doc.feature_index(id).ok_or_else(|| bad(cmd, format!("no feature `{after}`")))?;
    let name = s.doc.feature(id).map(|f| f.name.clone()).unwrap_or_default();
    let marker = s.doc.marker;
    if marker.is_some_and(|m| index >= m) {
        return Err(bad(cmd, format!("{name} is past the history marker: roll the history forward past it first")));
    }
    let (before_doc, before_model) = (s.doc.clone(), s.model.clone());
    s.doc_mut().marker = Some(index + 1);
    s.refresh();
    let mut out = make(s, p)?;
    // The new feature is before the marker, so the marker moves on by one.
    s.doc_mut().marker = marker.map(|m| m + 1);
    s.refresh();
    let broken = super::edit::newly_broken_in_history(&before_doc, &before_model, &s.doc, &s.model);
    if !broken.is_empty() && allow != Some(true) {
        let list: Vec<String> = broken.iter().map(|(n, e)| format!("{n} ({e})")).collect();
        return Err(bad(cmd, format!("adding it after {name} breaks {}; allow_errors: true makes it anyway", list.join("; "))));
    }
    if allow == Some(true) {
        let broken: Vec<_> = broken.into_iter().map(|(feature, error)| crate::schema::edit::BrokenFeature { feature, error }).collect();
        out["broken"] = serde_json::to_value(broken).map_err(|e| EngineError::Internal(cmd.into(), e.to_string()))?;
    }
    Ok(out)
}

fn fillet_at_marker(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.fillet";
    let kind = str_(p, "type").map(str::to_ascii_lowercase);
    let full_round = kind.as_deref() == Some("full_round");
    if full_round {
        if let Some(key) = crate::schema::features::FULL_ROUND_FORBIDDEN.iter().find(|&&k| p.get(k).is_some()) {
            return Err(bad(cmd, format!("a full round takes three faces and sets its own radius. Omit `{key}`")));
        }
        if p.get("faces").and_then(Value::as_array).is_none_or(|faces| faces.len() != 3) {
            return Err(bad(cmd, "a full round takes three flat faces in order: a side, the end to round and the parallel side"));
        }
    }
    // Keep these picks out of `faces`: older engines that ignore an unknown
    // option must see no selection, or they could round both perimeters.
    let between = p.get("between_faces").is_some();
    let mut faces = if !between && p.get("faces").is_some() { face_points(s, p, cmd)? } else { Vec::new() };
    let face_picked = (p.get("edges").is_none() && !faces.is_empty()).then(|| faces_body(s, p, &faces));
    let picks = if between {
        let (picks, supports) = between_face_picks(s, p, cmd)?;
        faces = supports;
        picks
    } else if let Some(picked) = &face_picked {
        EdgePicks { points: Vec::new(), body: picked.body.clone(), moved: Vec::new() }
    } else {
        edge_points(s, p, cmd)?
    };
    let edge_radii = own_edge_sizes(s, p, cmd, ("edge_radii", "radius", "radii"), picks.points.len())?;
    // `radius` stays the fillet's nominal radius (the first edge's, with `edge_radii`).
    let radius = if full_round {
        Expr::default()
    } else {
        let size_key = if kind.as_deref() == Some("two_distance") { "distance" } else { "radius" };
        let radius = req_expr(cmd, p, size_key)?;
        check_expr(s, &radius, Kind::Length, cmd, size_key)?;
        radius
    };
    let style = match kind.as_deref() {
        None | Some("constant") | Some("rolling_ball") => solidcraft_doc::FilletStyle::Constant,
        Some("full_round") => solidcraft_doc::FilletStyle::FullRound,
        Some("chord") | Some("chord_length") => solidcraft_doc::FilletStyle::Chord,
        Some("two_distance") => {
            let distance2 = req_expr(cmd, p, "distance2")?;
            check_expr(s, &distance2, Kind::Length, cmd, "distance2")?;
            solidcraft_doc::FilletStyle::TwoDistance { distance2, flip: bool_(p, "flip").unwrap_or(false) }
        }
        Some("curvature") | Some("g2") => solidcraft_doc::FilletStyle::Curvature,
        Some("variable") => {
            let radius2 = req_expr(cmd, p, "radius2")?;
            check_expr(s, &radius2, Kind::Length, cmd, "radius2")?;
            let start =
                p.get("start").and_then(vec3).ok_or_else(|| bad(cmd, "a variable fillet needs `start`: [x,y,z] near the end that takes `radius`"))?;
            let mut mid = Vec::new();
            // A `mid` or a knot that cannot be read would build another shape if skipped.
            let entries = match p.get("mid") {
                None | Some(Value::Null) => &[][..],
                Some(Value::Array(a)) => a,
                Some(_) => return Err(bad(cmd, "`mid` is a list of [position, radius] entries")),
            };
            for m in entries.iter().take(100) {
                let (Some(t), Some(r)) = (m.get(0).and_then(Value::as_f64), m.get(1)) else {
                    return Err(bad(cmd, "`mid` entries are [position, radius]"));
                };
                if !(t.is_finite() && t > 0.0 && t < 1.0) {
                    return Err(bad(cmd, "`mid` positions lie between 0 and 1 (from the start end)"));
                }
                let r = match r {
                    Value::String(x) => x.clone(),
                    Value::Number(n) => n.to_string(),
                    _ => return Err(bad(cmd, "a `mid` radius is a number or an expression")),
                };
                check_expr(s, &r, Kind::Length, cmd, "mid radius")?;
                mid.push((t, r.into()));
            }
            let smooth = p.get("smooth").and_then(Value::as_bool).unwrap_or(false);
            solidcraft_doc::FilletStyle::Variable { radius2, start: Position(start), mid, smooth }
        }
        Some("spline") => {
            let start = p
                .get("start")
                .and_then(vec3)
                .ok_or_else(|| bad(cmd, "a spline fillet needs `start`: [x,y,z] near the end its positions start from"))?;
            let knots: Vec<f64> = p
                .get("knots")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(Value::as_f64)
                .collect::<Option<_>>()
                .ok_or_else(|| bad(cmd, "a spline fillet's `knots` are numbers"))?;
            let mut radii = Vec::new();
            for r in p.get("radii").and_then(Value::as_array).into_iter().flatten().take(100) {
                let r = match r {
                    Value::String(x) => x.clone(),
                    Value::Number(n) => n.to_string(),
                    _ => return Err(bad(cmd, "a control radius is a number or an expression")),
                };
                check_expr(s, &r, Kind::Length, cmd, "control radius")?;
                radii.push(Expr::from(r));
            }
            // All control radii (`radius` and `radii`) plus the degree (1…3) plus one.
            if radii.is_empty() || !(radii.len() + 3..=radii.len() + 5).contains(&knots.len()) {
                return Err(bad(
                    cmd,
                    "a spline fillet needs `radii` (the control radii after `radius`) and `knots` (as many as all control radii, the degree 1…3 and one more)",
                ));
            }
            solidcraft_doc::FilletStyle::Spline { start: Position(start), knots, radii }
        }
        Some(o) => {
            return Err(bad(cmd, format!("unknown fillet type `{o}` (constant, chord, two_distance, full_round, variable, spline or curvature)")));
        }
    };
    let fit = match str_(p, "fit").map(str::to_ascii_lowercase).as_deref() {
        // `keep_edge`, from older scripts, is the default fit now: it builds that round.
        None | Some("exact" | "keep_edge") => solidcraft_doc::FilletFit::Exact,
        Some("reduce") => solidcraft_doc::FilletFit::Reduce,
        Some("taper") => solidcraft_doc::FilletFit::Taper,
        Some(o) => return Err(bad(cmd, format!("unknown fit `{o}` (exact, reduce or taper)"))),
    };
    if !fit.is_exact() && !style.is_constant() {
        return Err(bad(cmd, "`fit: reduce` and `fit: taper` take a constant radius"));
    }
    // What fills the corners where three blended edges meet.
    let corner = match str_(p, "corner").map(str::to_ascii_lowercase).as_deref() {
        None | Some("rolling") => solidcraft_doc::FilletCorner::Rolling,
        Some("g2") => solidcraft_doc::FilletCorner::G2,
        Some(o) => return Err(bad(cmd, format!("unknown corner `{o}` (rolling or g2)"))),
    };
    if !corner.is_rolling() && (!style.is_constant() || !fit.is_exact()) {
        return Err(bad(cmd, "`corner: g2` is built for a constant-radius fillet (`type: constant`, `fit: exact`) only"));
    }
    // Corner setbacks: each a vertex and the distance its patch starts along the edges there.
    let mut setbacks = Vec::new();
    if let Some(list) = p.get("setbacks") {
        let list = list.as_array().ok_or_else(|| bad(cmd, "`setbacks` is a list of {vertex: [x,y,z], distance: expr}"))?;
        for item in list {
            let vertex = item.get("vertex").and_then(vec3).ok_or_else(|| bad(cmd, "each setback needs `vertex`: [x,y,z] at the corner"))?;
            let distance = expr(item, "distance").ok_or_else(|| match item.get("distance") {
                None | Some(Value::Null) => bad(cmd, "each setback needs `distance`: a length"),
                given => bad(cmd, format!("a setback's `distance` {}", expr_problem(given))),
            })?;
            check_expr(s, &distance, Kind::Length, cmd, "setback distance")?;
            setbacks.push(solidcraft_doc::CornerSetback { vertex: Position(vertex), distance });
        }
        if !setbacks.is_empty() && (!style.is_constant() || !fit.is_exact()) {
            return Err(bad(cmd, "`setbacks` are built for a constant-radius fillet (`type: constant`, `fit: exact`) only"));
        }
    }
    // How two rounds turn at a sharp side edge: a new fillet mitres them, sweeping a turn only
    // where the mitre does not build (`auto`), except one at per-edge radii, which is mitred;
    // `swept` sweeps each turn where the swept turn builds and mitres the rest.
    let turn = match str_(p, "turn").map(str::to_ascii_lowercase).as_deref() {
        None if edge_radii.is_empty() && !full_round => solidcraft_doc::FilletTurn::Auto,
        Some("auto") => solidcraft_doc::FilletTurn::Auto,
        None | Some("mitre") => solidcraft_doc::FilletTurn::Mitre,
        Some("swept") => solidcraft_doc::FilletTurn::Swept,
        Some(o) => return Err(bad(cmd, format!("unknown turn `{o}` (auto, mitre or swept)"))),
    };
    // What a round bigger than a face beside its edge does at that face's far edge: a new
    // fillet keeps it (#30466); `roll_past` rolls past it and swallows it, as before.
    let overflow = overflow_param(p, cmd)?.unwrap_or(solidcraft_doc::FilletOverflow::NEW);
    let tangent_chain = optional_flag(p, "tangent_chain", !full_round && !between, cmd)?;
    if !edge_radii.is_empty()
        && (!style.is_constant() || !fit.is_exact() || !corner.is_rolling() || !setbacks.is_empty() || !turn.takes_edge_radii() || tangent_chain)
    {
        return Err(bad(cmd, solidcraft_doc::EDGE_RADII_TAKE));
    }
    let picked_edges = picks.points.len();
    let style = if between && !faces.is_empty() {
        if !style.is_constant() || !fit.is_exact() || !corner.is_rolling() || !setbacks.is_empty() {
            return Err(bad(cmd, "replacing a chamfer requires a constant radius, exact fit and no corner options"));
        }
        solidcraft_doc::FilletStyle::AcrossChamfer
    } else {
        style
    };
    let kind = FeatureKind::Fillet {
        faces: faces.into_iter().map(FacePick).collect(),
        edges: picks.points.into_iter().map(Position).collect(),
        radius,
        body: picks.body.map(BodyName::from),
        style,
        fit,
        corner,
        setbacks,
        turn,
        tangent_chain,
        edge_radii,
        overflow,
        saved_radii: Vec::new(),
    };
    let mut out = match &face_picked {
        Some(picked) => add_face_feature(picked, s, p, kind)?,
        None => add_feature(s, p, kind)?,
    };
    tell_moved_picks(&mut out, &picks.moved, picked_edges);
    // The radii the fillet chose for a full round or a reduced fit.
    if let Some(id) = out.get("feature").and_then(Value::as_u64)
        && let Some(state) = s.model.result(id).map(|res| &res.state)
        && let Some(r) = state.fitted_radius(id)
    {
        out["radius_applied"] = serde_json::json!(r);
        let each: Vec<AppliedRadius> =
            state.fitted_edges(id).unwrap_or_default().into_iter().map(|(p, radius)| AppliedRadius { edge: [p.x, p.y, p.z], radius }).collect();
        out["radii_applied"] = serde_json::to_value(each).map_err(|e| EngineError::Internal(cmd.into(), e.to_string()))?;
    }
    Ok(out)
}

/// The `overflow` a fillet or a chamfer asks for, `None` when it is not given.
fn overflow_param(p: &Value, cmd: &str) -> Result<Option<solidcraft_doc::FilletOverflow>> {
    match str_(p, "overflow").map(str::to_ascii_lowercase).as_deref() {
        None => Ok(None),
        Some("keep_edges") => Ok(Some(solidcraft_doc::FilletOverflow::KeepEdges)),
        Some("roll_past") => Ok(Some(solidcraft_doc::FilletOverflow::RollPast)),
        Some(o) => Err(bad(cmd, format!("unknown overflow `{o}` (keep_edges or roll_past)"))),
    }
}

fn chamfer(s: &mut Session, p: &Value) -> Result<Value> {
    after_feature(s, p, "solid.chamfer", chamfer_at_marker)
}

/// Each picked edge's own size, in the order of `edges` (all blended in one feature): the list `key`,
/// of `one`s (`many`), one per each of the `picked` edges. Empty where it isn't given.
fn own_edge_sizes(s: &Session, p: &Value, cmd: &str, (key, one, many): (&str, &str, &str), picked: usize) -> Result<Vec<Expr>> {
    let Some(list) = p.get(key).filter(|list| !list.is_null()) else { return Ok(Vec::new()) };
    let list = list.as_array().ok_or_else(|| bad(cmd, format!("`{key}` is a list of {many}, one per picked edge in the order of `edges`")))?;
    let mut sizes = Vec::with_capacity(list.len());
    for size in list {
        let size = match size {
            Value::String(x) => x.clone(),
            Value::Number(n) => n.to_string(),
            _ => return Err(bad(cmd, format!("an edge {one} is a number or an expression"))),
        };
        check_expr(s, &size, Kind::Length, cmd, &format!("edge {one}"))?;
        sizes.push(Expr::from(size));
    }
    if sizes.len() != picked {
        return Err(bad(cmd, format!("`{key}` gives {} {many} for {picked} picked edges: one per edge, in the order of `edges`", sizes.len())));
    }
    Ok(sizes)
}

fn chamfer_at_marker(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.chamfer";
    let faces = if p.get("faces").is_some() { face_points(s, p, cmd)? } else { Vec::new() };
    let face_picked = (p.get("edges").is_none() && !faces.is_empty()).then(|| faces_body(s, p, &faces));
    let mut picks = match &face_picked {
        Some(picked) => EdgePicks { points: Vec::new(), body: picked.body.clone(), moved: Vec::new() },
        None => edge_points(s, p, cmd)?,
    };
    // The edges' body is the chamfer's only where every picked face is on it too.
    if str_(p, "body").is_none() && !faces.is_empty() {
        let st = s.model.state();
        picks.body = picks.body.filter(|b| faces.iter().all(|f| super::face::bodies_on_boundary(&st, *f).contains(b)));
    }
    let distance = req_expr(cmd, p, "distance")?;
    check_expr(s, &distance, Kind::Length, cmd, "distance")?;
    let (distance2, angle) = (optional_expr(p, "distance2", cmd)?, optional_expr(p, "angle", cmd)?);
    if let Some(d) = &distance2 {
        check_expr(s, d, Kind::Length, cmd, "distance2")?;
    }
    if let Some(a) = &angle {
        check_expr(s, a, Kind::Angle, cmd, "angle")?;
    }
    if distance2.is_some() && angle.is_some() {
        return Err(bad(cmd, "give `distance2` or `angle`, not both"));
    }
    let flip = bool_(p, "flip").unwrap_or(false);
    // How the chamfers close a corner where every edge is chamfered (#14244): a new chamfer is
    // mitred unless asked, as every chamfer was before the option.
    let corner = match str_(p, "corner").map(str::to_ascii_lowercase).as_deref() {
        None | Some("mitre" | "miter") => solidcraft_doc::ChamferCorner::Mitre,
        Some("chamfer") => solidcraft_doc::ChamferCorner::Chamfer,
        Some(o) => return Err(bad(cmd, format!("unknown corner `{o}` (mitre or chamfer)"))),
    };
    // What a chamfer bigger than a face beside its edge does at that face's far edge (#36390).
    let overflow = overflow_param(p, cmd)?.unwrap_or(solidcraft_doc::FilletOverflow::NEW_CHAMFER);
    if corner == solidcraft_doc::ChamferCorner::Chamfer && (distance2.is_some() || angle.is_some()) {
        return Err(bad(cmd, solidcraft_doc::CHAMFER_CORNER_EQUAL_ONLY));
    }
    let picked_edges = picks.points.len();
    // `distance` stays the chamfer's nominal distance (the first edge's, with `edge_distances`).
    let edge_distances = own_edge_sizes(s, p, cmd, ("edge_distances", "distance", "distances"), picked_edges)?;
    let tangent_chain = bool_(p, "tangent_chain").unwrap_or(true);
    if !edge_distances.is_empty() && (distance2.is_some() || angle.is_some() || !corner.is_mitre() || !overflow.is_roll_past() || tangent_chain) {
        return Err(bad(cmd, solidcraft_doc::EDGE_DISTANCES_TAKE));
    }
    let kind = FeatureKind::Chamfer {
        faces: faces.into_iter().map(FacePick).collect(),
        edges: picks.points.into_iter().map(Position).collect(),
        distance,
        distance2,
        angle,
        flip,
        body: picks.body.map(BodyName::from),
        tangent_chain,
        edge_distances,
        measure: solidcraft_doc::ChamferMeasure::NEW,
        corner,
        overflow,
    };
    let mut out = match &face_picked {
        Some(picked) => add_face_feature(picked, s, p, kind)?,
        None => add_feature(s, p, kind)?,
    };
    tell_moved_picks(&mut out, &picks.moved, picked_edges);
    Ok(out)
}

/// Parse upstream feature references (`body_features`, `tool_features`, `target_features`) by id
/// or name into deduplicated `FeatureId`s. Absent or `null` returns an empty list.
pub(crate) fn feature_body_refs(s: &Session, p: &Value, key: &str, cmd: &str) -> Result<Vec<solidcraft_doc::FeatureId>> {
    let items: Vec<&Value> = match p.get(key) {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(a)) if a.len() <= 10_000 => a.iter().collect(),
        Some(Value::Array(_)) => return Err(bad(cmd, format!("too many `{key}`"))),
        Some(one @ (Value::Number(_) | Value::String(_))) => vec![one],
        Some(_) => return Err(bad(cmd, format!("`{key}` must be a list of feature ids or names"))),
    };
    let mut ids = Vec::with_capacity(items.len());
    for v in items {
        let id = match v {
            Value::Number(n) => {
                let id = n.as_u64().ok_or_else(|| bad(cmd, format!("`{key}` entries must be feature ids or names")))?;
                if s.doc.feature(id).is_none() {
                    return Err(bad(cmd, format!("no feature {id}")));
                }
                solidcraft_doc::FeatureId(id)
            }
            Value::String(name) => {
                let f = s
                    .doc
                    .features
                    .iter()
                    .find(|f| f.component == s.active_component && f.name == *name)
                    .or_else(|| s.doc.find_feature(name))
                    .ok_or_else(|| bad(cmd, format!("no feature `{name}`")))?;
                solidcraft_doc::FeatureId(f.id)
            }
            _ => return Err(bad(cmd, format!("`{key}` entries must be feature ids or names"))),
        };
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    Ok(ids)
}

/// Resolve current live (non-envelope) body names for explicit `bodies` plus dynamic `features`,
/// deduplicating while preserving order.
pub(crate) fn resolved_body_names(s: &Session, explicit: &[String], features: &[solidcraft_doc::FeatureId]) -> Vec<String> {
    let st = s.model.state();
    let placed_names: Option<Vec<String>> = (!features.is_empty() && !s.doc.occurrences.is_empty() && explicit.iter().any(|n| st.body(n).is_none()))
        .then(|| s.doc.body_frames_with_source(&st).into_iter().map(|(w, ..)| w).collect());
    let mut out = Vec::with_capacity(explicit.len() + features.len());
    for name in explicit {
        if !features.is_empty() {
            let exists = st.body(name).is_some() || placed_names.as_ref().is_some_and(|p| p.iter().any(|w| w == name));
            if !exists {
                continue;
            }
        }
        if !out.contains(name) {
            out.push(name.clone());
        }
    }
    for id in features {
        if s.doc.feature(id.0).is_some_and(|f| f.suppressed) {
            continue;
        }
        for name in st.feature_body_names(id.0) {
            if !out.iter().any(|s| s == name) {
                out.push(name.to_string());
            }
        }
    }
    out
}

/// Refuse when explicit + feature-resolved bodies span differently placed component frames so a
/// single local Move, Scale, or Align motion never silently misplaces bodies across frames.
pub(crate) fn check_feature_body_frames(
    s: &Session,
    cmd: &str,
    bodies: &[String],
    body_features: &[solidcraft_doc::FeatureId],
    verb: &str,
) -> Result<()> {
    if s.doc.occurrences.is_empty() && s.doc.body_offsets.is_empty() {
        return Ok(());
    }
    let st = s.model.state();
    let resolved = resolved_body_names(s, bodies, body_features);
    let body_frames = s.placed_document().body_frames_with_source(&st);
    let find_frame = |name: &str| body_frames.iter().find(|(world, own, ..)| world == name || own == name).map(|(.., m)| *m);
    let same_frame =
        |a: &solidcraft_doc::Mat, b: &solidcraft_doc::Mat| a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() <= 1e-9);
    let Some(f0) = resolved.first().and_then(|first| find_frame(first)) else {
        return Ok(());
    };
    for name in resolved.iter().skip(1) {
        if let Some(m) = find_frame(name)
            && !same_frame(&f0, &m)
        {
            return Err(bad(cmd, format!("{verb} bodies must share one component frame")));
        }
    }
    // Check an empty feature only via its own component frame; a feature that already resolved to
    // live bodies has its actual body frames checked above (e.g. a root Fillet on a placed part).
    for fid in body_features {
        if let Some(src) = s.doc.feature(fid.0)
            && !src.suppressed
            && st.feature_body_names(fid.0).is_empty()
        {
            let cf = s.doc.component_transform(src.component);
            if !same_frame(&f0, &cf) {
                return Err(bad(cmd, format!("{verb} bodies must share one component frame")));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
thread_local! {
    static COMBINE_DESIGN_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Every body's world name, source name, part, placement and frame, as a combine reads them.
fn combine_frames(s: &Session) -> Vec<(String, String, u64, Vec<u64>, solidcraft_doc::Mat)> {
    #[cfg(test)]
    COMBINE_DESIGN_READS.with(|c| c.set(c.get() + 1));
    s.doc.body_frames_with_source(&s.model.state())
}

/// Every placement of every part, as a combine reads them.
fn combine_placements(s: &Session) -> Vec<(u64, Vec<u64>, solidcraft_doc::Mat)> {
    #[cfg(test)]
    COMBINE_DESIGN_READS.with(|c| c.set(c.get() + 1));
    s.doc.placements()
}

/// The bodies a combine changes or consumes, as one placement of a part: a body of a part that is
/// placed more than once is copied at its placement into a component of its own (no link), and its
/// placement is removed from the part, so the other placements keep their link and place.
/// Returns the names to combine, and (body, copy, note anchor) for each body made independent. A
/// note says so (the design's notes list it), and a placement a joint holds is refused.
fn separate_placements(
    s: &mut Session,
    cmd: &str,
    target: &str,
    tools: Vec<String>,
    keep_tools: bool,
    join: bool,
) -> Result<(String, Vec<String>, Vec<(String, String, Vec3)>)> {
    // (name as given, is the target)
    let wanted: Vec<(String, bool)> = std::iter::once((target.to_string(), true)).chain(tools.iter().map(|t| (t.clone(), false))).collect();
    // The design changes only when a body is separated: its frames and placements are read once,
    // and again after each separation, not for every body (#28849).
    let mut frames = combine_frames(s);
    let mut placements: Option<Vec<(u64, Vec<u64>, solidcraft_doc::Mat)>> = None;
    // Each body by its part, placement and source name, which stay as the others are separated.
    let mut keys = Vec::new();
    for (name, is_target) in &wanted {
        let key = frames.iter().find(|f| f.0 == *name).map(|f| (f.2, f.3.clone(), f.1.clone()));
        keys.push((name.clone(), *is_target, key));
    }
    let mut done: Vec<(String, String, Vec3)> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut target_component = None;
    for i in 0..keys.len() {
        let Some((name, is_target, key)) = keys.get(i).cloned() else {
            break;
        };
        let Some((comp, path, source)) = key else {
            names.push(name);
            continue;
        };
        let shared = placements.get_or_insert_with(|| combine_placements(s)).iter().filter(|(c, ..)| *c == comp).count() > 1;
        let own = if is_target { s.active_component == comp } else { keep_tools || Some(comp) == target_component };
        // A cut's or intersect's tool that is a further placement is kept, with a warning (#20040).
        let kept_tool = !is_target && !join && frames.iter().any(|f| f.0 == name && f.0 != f.1);
        if !shared || own || kept_tool {
            if is_target {
                target_component = Some(comp);
            }
            // The name now: separating other placements renumbers them. The target is a body of
            // the model: a further placement of it is its source's body.
            let current = frames.iter().find(|f| f.2 == comp && f.3 == path && f.1 == source);
            let own_name = current.map(|f| if is_target { f.1.clone() } else { f.0.clone() });
            names.push(own_name.unwrap_or(name));
            continue;
        }
        // The name now (earlier separations can renumber the placements), and where it stands.
        let world = match frames.iter().find(|f| f.2 == comp && f.3 == path && f.1 == source) {
            Some(f) => f.4,
            None => {
                names.push(name);
                continue;
            }
        };
        let occurrence = match path.as_slice() {
            [only] => *only,
            _ => {
                return Err(bad(
                    cmd,
                    format!("`{name}` is placed inside an assembly that is placed more than once: make that placement independent first"),
                ));
            }
        };
        let held = s.doc.assembly.joints.iter().any(|j| j.a.occurrences().chain(j.b.occurrences()).any(|o| o == occurrence));
        if held {
            return Err(bad(
                cmd,
                format!("`{name}` is a placement with a joint: remove its joints first, as making it independent would delete them"),
            ));
        }
        // The bodies of the placement, to find each one's copy in the independent one.
        let bodies: Vec<String> = frames.iter().filter(|f| f.2 == comp && f.3 == path).map(|f| f.1.clone()).collect();
        let index = bodies.iter().position(|b| *b == source);
        let made = s.execute("component.paste_new", &json!({"component": comp, "occurrence": occurrence}))?;
        let copy_comp = made["component"].as_u64().ok_or_else(|| bad(cmd, format!("`{name}` could not be copied")))?;
        let copy_occurrence = made["occurrence"].as_u64();
        // A pattern copying the part from this placement loses the part, as when the placement is
        // deleted: left naming a placement that is gone, it would copy the first one instead.
        let placement = std::collections::BTreeSet::from([occurrence]);
        s.doc_mut().remove_pattern_seeds(&placement)?;
        s.doc_mut().remove_occurrences(&placement);
        s.refresh();
        frames = combine_frames(s);
        placements = None;
        let first = copy_occurrence.map(|o| vec![o]);
        let copies: Vec<_> = frames.iter().filter(|f| f.2 == copy_comp && first.as_ref().is_none_or(|p| f.3.last() == p.last())).collect();
        let copy = copies.get(index.unwrap_or(0)).map(|f| f.0.clone()).ok_or_else(|| bad(cmd, format!("`{name}` could not be found in its copy")))?;
        // The placement is gone: a later body named at it is the same body of the copy. Looked up
        // where it was, its name would mean another placement's body, or none.
        for (_, _, later) in keys.iter_mut().skip(i.saturating_add(1)) {
            if let Some((c, p, b)) = later
                && *c == comp
                && *p == path
                && let Some(theirs) = bodies.iter().position(|x| x == b).and_then(|k| copies.get(k))
            {
                (*c, *p, *b) = (theirs.2, theirs.3.clone(), theirs.1.clone());
            }
        }
        if is_target {
            target_component = Some(copy_comp);
        }
        done.push((name.clone(), copy.clone(), Vec3::new(world[3][0], world[3][1], world[3][2])));
        names.push(copy);
    }
    let mut it = names.into_iter();
    let target = it.next().unwrap_or_else(|| target.to_string());
    let tools: Vec<String> = it.collect();
    for (from, to, anchor) in &done {
        let text = format!(
            "`{from}` was one of several placements of a part. Combining it made it independent: a copy at its placement, `{to}`, unlinked from the part. The other placements keep their link and places."
        );
        let id = s.doc_mut().new_object_id()?;
        s.doc_mut().notes.push(solidcraft_doc::notes::Note {
            id,
            anchor: *anchor,
            text,
            hidden: false,
            component: 0,
            plane: None,
            color: None,
            requirement: false,
        });
    }
    Ok((target, tools, done))
}

/// A part a command placed again, whose new placements place a copy of it of its own
/// ([`place_used_parts_apart`]).
pub(crate) struct PlacedApart {
    /// Each new placement of the part, and the placement of the copy that took its place.
    pub(crate) placements: Vec<(u64, u64)>,
    /// What the reply says.
    pub(crate) said: IndependentPlacement,
}

impl PlacedApart {
    /// The placement that took the place of new placement `id`, or `id`.
    pub(crate) fn now(apart: &[PlacedApart], id: u64) -> u64 {
        apart.iter().flat_map(|a| &a.placements).find(|(was, _)| *was == id).map_or(id, |(_, now)| *now)
    }
}

/// After a command placed parts again (`made`: its new placements; `occurrence.copy`, Mirror
/// Components, a pattern's free copies): a Combine that builds without them and uses up a body of
/// such a part, tools not kept, would take that body from every placement, which it refuses
/// ([`solidcraft_doc::combine_used_parts`]). So the new placements of that part place a copy of it
/// of its own instead, made as Paste New makes it: the part as it is shown, all of its features
/// (the later ones too) and the body the Combine used up removed. The Combine keeps the placement
/// it used, and nothing else in the design changes. A note says so, as a Combine's does when it
/// makes a placement independent ([`separate_placements`]). Only the parts that the new placements
/// alone place more than once there: a Combine that fails without them stays as it was.
/// `source`: the placement copied and its path, whose marks the copy takes (`occurrence.copy`).
pub(crate) fn place_used_parts_apart(
    s: &mut Session,
    cmd: &str,
    made: &[u64],
    source: Option<(&solidcraft_doc::Occurrence, &[u64])>,
) -> Result<Vec<PlacedApart>> {
    let new_of = |doc: &solidcraft_doc::Document, part: u64| -> Vec<u64> {
        made.iter().copied().filter(|id| doc.occurrences.iter().any(|o| o.id == *id && o.component == part)).collect()
    };
    // Each part, once, that a Combine (keep_tools false) uses up a body of and that the new
    // placements alone place more than once where it stands: (part, Combine, body). `built`: only
    // a Combine that builds; `added`: how many new placements of a part are not in `s.doc`.
    let used_parts = |s: &Session, built: bool, added: &dyn Fn(u64) -> usize| -> Vec<(u64, String, String)> {
        let mut parts: Vec<(u64, String, String)> = Vec::new();
        let combines: std::collections::HashMap<u64, &solidcraft_doc::Feature> =
            s.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Combine { keep_tools: false, .. })).map(|f| (f.id, f)).collect();
        if made.is_empty() || combines.is_empty() {
            return parts;
        }
        // Each result's model is the next one's start, in timeline order; a skipped one (suppressed
        // or after the marker) built nothing.
        let mut before: Option<&solidcraft_doc::ModelState> = None;
        for r in s.model.results.iter().filter(|r| !r.skipped) {
            if let (Some(f), Some(st)) = (combines.get(&r.id), before)
                && (!built || r.error.is_none())
            {
                for used in solidcraft_doc::combine_used_parts(&s.doc, st, f) {
                    let new = new_of(&s.doc, used.part).len().saturating_add(added(used.part));
                    let placed = used.placements.saturating_add(added(used.part));
                    if new > 0 && placed > 1 && placed.saturating_sub(new) <= 1 && parts.iter().all(|p| p.0 != used.part) {
                        parts.push((used.part, f.name.clone(), used.tool.0.clone()));
                    }
                }
            }
            before = Some(&*r.state);
        }
        parts
    };
    let maybe = used_parts(s, false, &|_| 0);
    if maybe.is_empty() {
        return Ok(Vec::new());
    }
    // Which of those Combines build without the new placements: one that fails for another reason
    // used nothing up, and its part stays placed again.
    let aside: Vec<solidcraft_doc::Occurrence> =
        s.doc.occurrences.iter().filter(|o| made.contains(&o.id) && maybe.iter().any(|p| p.0 == o.component)).cloned().collect();
    let mut without = s.scratch();
    without.doc_mut().occurrences.retain(|o| !aside.iter().any(|a| a.id == o.id));
    without.refresh();
    let parts = used_parts(&without, true, &|part| aside.iter().filter(|o| o.component == part).count());
    drop(without);
    if parts.is_empty() {
        return Ok(Vec::new());
    }
    // The new placements of every such part go at once: each copy is made of the design as it was
    // before them, with the Combines built.
    let mine: Vec<solidcraft_doc::Occurrence> = aside.into_iter().filter(|o| parts.iter().any(|p| p.0 == o.component)).collect();
    let doc = s.doc_mut();
    // A mirror image of a part is not one now: it no longer follows the placement it mirrors.
    doc.assembly.mirrors.retain(|m| !mine.iter().any(|o| o.id == m.occurrence));
    doc.remove_occurrences(&mine.iter().map(|o| o.id).collect::<std::collections::BTreeSet<u64>>());
    s.refresh();
    let name_of = |doc: &solidcraft_doc::Document, id: u64| doc.components.iter().find(|c| c.id == id).map(|c| c.name.clone()).unwrap_or_default();
    let mut apart = Vec::new();
    for (part, combine, body) in parts {
        let placed: Vec<&solidcraft_doc::Occurrence> = mine.iter().filter(|o| o.component == part).collect();
        let Some(first) = placed.first() else { continue };
        let part_name = name_of(&s.doc, part);
        let refused = |why: &str| {
            bad(
                cmd,
                format!(
                    "`{combine}` used up `{body}` of {part_name}, so a new placement of it is made a copy of its own, as Paste New makes it, and that is refused: {why}"
                ),
            )
        };
        // Made from the placement copied, when there is one: the copy takes its marks.
        let (from, path) = match source.filter(|(o, _)| o.component == part) {
            Some((o, path)) => (Some(o.clone()), json!({"path": path})),
            None => (None, json!({})),
        };
        let pasted = super::component_clone::paste(s, part, from, first.transform, first.parent, &path).map_err(|e| match e {
            EngineError::BadParams { msg, .. } => refused(&msg),
            other => other,
        })?;
        let (Some(copy), Some(now)) = (pasted["component"].as_u64(), pasted["occurrence"].as_u64()) else {
            return Err(refused("it placed no copy"));
        };
        let doc = s.doc_mut();
        // The other new placements place the copy where they were.
        let mut placements = vec![(first.id, now)];
        for o in placed.iter().skip(1) {
            placements.push((o.id, doc.add_occurrence(copy, o.parent, o.transform)?));
        }
        let copy_name = name_of(doc, copy);
        let at = solidcraft_doc::joints::occurrence_world(doc, now);
        let what = if placements.len() == 1 { "the new placement is" } else { "the new placements place" };
        let text = format!(
            "`{combine}` used up `{body}` of {part_name}: placed again, {part_name} would lose it at every placement, and `{combine}` would fail. So {what} a copy of its own, {copy_name}, as Paste New makes it, unlinked from {part_name}."
        );
        let id = doc.new_object_id()?;
        doc.notes.push(solidcraft_doc::notes::Note {
            id,
            anchor: Vec3::new(at[3][0], at[3][1], at[3][2]),
            text,
            hidden: false,
            component: 0,
            plane: None,
            color: None,
            requirement: false,
        });
        apart.push(PlacedApart { placements, said: IndependentPlacement { part: part_name, copy: copy_name, component: copy, combine, body } });
    }
    s.refresh();
    Ok(apart)
}

fn combine(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.combine";
    let target = str_(p, "target").ok_or_else(|| bad(cmd, "`target` must be a body name"))?.to_string();
    let tools = string_list(cmd, p, "tools")?;
    let tool_features = feature_body_refs(s, p, "tool_features", cmd)?;
    if tools.is_empty() && tool_features.is_empty() {
        return Err(bad(cmd, "`tools` must list bodies"));
    }
    let op = match str_(p, "operation") {
        None => Operation::Join,
        Some(o) => Operation::parse(o).filter(|o| *o != Operation::NewBody).ok_or_else(|| bad(cmd, "operation must be join, cut or intersect"))?,
    };
    // A cut's clearance (#3774): each tool grown by it before it cuts. A value given that is no
    // expression is refused, never read as none (`null` is none).
    let given = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
    let offset = expr(p, "offset");
    if given("offset") && offset.is_none() {
        return Err(bad(cmd, format!("`offset` {}", expr_problem(p.get("offset")))));
    }
    if given("offset_edges") && str_(p, "offset_edges").is_none() {
        return Err(bad(cmd, "`offset_edges` must be sharp or round"));
    }
    if let Some(d) = &offset {
        if op != Operation::Cut {
            return Err(bad(cmd, "`offset` is only for a cut"));
        }
        check_expr(s, d, Kind::Length, cmd, "offset")?;
    }
    let offset_edges = match str_(p, "offset_edges") {
        None => OffsetEdges::Sharp,
        Some(_) if offset.is_none() => return Err(bad(cmd, "`offset_edges` needs an `offset`")),
        Some(e) => OffsetEdges::parse(e).ok_or_else(|| bad(cmd, "`offset_edges` must be sharp or round"))?,
    };
    // Only these tool faces move; none given: every face of every tool.
    let offset_faces = match p.get("offset_faces").filter(|v| !v.is_null()) {
        None => Vec::new(),
        Some(_) if offset.is_none() => return Err(bad(cmd, "`offset_faces` needs an `offset`")),
        Some(v) => {
            let a = v
                .as_array()
                .filter(|a| !a.is_empty() && a.len() <= 1000)
                .ok_or_else(|| bad(cmd, "`offset_faces` must list 1…1000 points on tool faces"))?;
            a.iter().map(|f| super::face::face_ref(s, f, None, cmd).map(FacePick)).collect::<Result<Vec<_>>>()?
        }
    };
    // The rounding radius; none given: the offset's size.
    let offset_radius = expr(p, "offset_radius");
    if given("offset_radius") && offset_radius.is_none() {
        return Err(bad(cmd, format!("`offset_radius` {}", expr_problem(p.get("offset_radius")))));
    }
    if let Some(r) = &offset_radius {
        if offset_edges != OffsetEdges::Round {
            return Err(bad(cmd, "`offset_radius` needs `offset_edges: round`"));
        }
        check_expr(s, r, Kind::Length, cmd, "offset_radius")?;
        if !built_length(s, r).is_ok_and(|v| v > 0.0) {
            return Err(bad(cmd, "`offset_radius` must be positive"));
        }
    }
    let keep_tools = bool_(p, "keep_tools").unwrap_or(false);
    // A body that is one of several placements of a part is made independent first, so the
    // combine takes this placement only.
    let (target, tools, made_independent) = separate_placements(s, cmd, &target, tools, keep_tools, op == Operation::Join)?;
    // The copies now precede the suppressed Combine. Its replacement and any transfer
    // of the result to a new component belong after that slot.
    if let Some(at) = s.redefining.and_then(|id| s.doc.feature_index(id)) {
        s.doc_mut().marker = Some(at + 1);
    }
    // Where the one tool goes against the target (#23542).
    let placement = super::joints::constraint::combine_placement(s, p, &target, &tools, cmd)?;
    let mut out = add_feature(
        s,
        p,
        FeatureKind::Combine {
            target: target.clone().into(),
            tools: tools.into_iter().map(BodyName).collect(),
            tool_features,
            operation: op,
            keep_tools,
            offset,
            offset_edges,
            offset_faces,
            offset_radius,
            placement,
        },
    )?;
    if !made_independent.is_empty() {
        out["independent"] = json!(made_independent.iter().map(|(from, to, _)| json!({"body": from, "copy": to})).collect::<Vec<_>>());
    }
    // How free a placed tool is left: 0 when its rules fix it (#23542).
    if let Some(Ok(placed)) = out["feature"].as_u64().and_then(|id| s.model.combine_placement(&s.doc, id)) {
        out["dof"] = json!(placed.dof);
    }
    // New Component: the result goes into a component of its own.
    if bool_(p, "new_component").unwrap_or(false) {
        let name = str_(p, "component_name").map(str::to_string).unwrap_or_else(|| format!("{target} Combined"));
        let c = s.execute("component.create", &json!({"name": name, "activate": false}))?;
        // Every piece of it: a cut may leave the target in several bodies.
        let mut bodies = vec![json!(target)];
        bodies.extend(out["created_bodies"].as_array().into_iter().flatten().cloned());
        super::component::transfer_constructor_result(s, &json!({"bodies": bodies, "component": c["component"]}))?;
        out["component"] = c["component"].clone();
    }
    Ok(out)
}

/// Convert a rigid matrix to the Move feature's existing translation/axis/angle form before
/// frame mapping. The original matrix is validated before any information is discarded. A matrix
/// turns about the world origin, so the origin is given explicitly: an omitted one would mean the
/// moved body's own frame's origin on a placed component.
pub(crate) fn move_matrix_params(p: &Value) -> Result<Option<Value>> {
    let Some(matrix) = p.get("matrix") else { return Ok(None) };
    let cmd = "solid.move";
    if ["translate", "axis", "angle", "origin", "about"].iter().any(|k| p.get(k).is_some()) {
        return Err(bad(cmd, "matrix cannot be combined with translate, axis, angle, origin or about"));
    }
    let m = super::component::matrix::rigid(matrix, super::component::matrix::tolerance(p, cmd)?, cmd)?;
    let (axis, angle) = super::component::matrix::axis_angle(&m);
    let mut out = p.clone();
    if let Some(obj) = out.as_object_mut() {
        obj.remove("matrix");
        obj.remove("tolerance");
        obj.insert("translate".into(), json!([format!("{} mm", m[3][0]), format!("{} mm", m[3][1]), format!("{} mm", m[3][2])]));
        obj.insert("origin".into(), json!(["0 mm", "0 mm", "0 mm"]));
        obj.insert("axis".into(), json!([axis.x, axis.y, axis.z]));
        obj.insert("angle".into(), json!(format!("{angle} rad")));
    }
    Ok(Some(out))
}

fn finger_joint(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.finger_joint";
    let body_features = feature_body_refs(s, p, "body_features", cmd)?;
    let bodies = match p.get("bodies") {
        None | Some(Value::Null) if body_features.is_empty() => s
            .selection
            .iter()
            .filter_map(|selection| match selection {
                crate::Sel::Body { name } => Some(name.clone()),
                _ => None,
            })
            .collect(),
        None | Some(Value::Null) => Vec::new(),
        Some(_) => string_list(cmd, p, "bodies")?,
    };
    let mut seen = std::collections::BTreeSet::new();
    if bodies.iter().any(|name| !seen.insert(name)) {
        return Err(bad(cmd, "`bodies` must not repeat a body"));
    }
    let resolved = if body_features.is_empty() { bodies.clone() } else { resolved_body_names(s, &bodies, &body_features) };
    if !(2..=solidcraft_doc::MAX_FINGER_JOINT_BODIES).contains(&resolved.len()) {
        let base = format!("`bodies` must name 2 to {} different bodies", solidcraft_doc::MAX_FINGER_JOINT_BODIES);
        let detail = if !body_features.is_empty() && resolved.len() < 2 {
            let st = s.model.state();
            let reasons: Vec<String> = body_features
                .iter()
                .filter_map(|id| {
                    let f = s.doc.feature(id.0)?;
                    if f.suppressed {
                        Some(format!("`{}` is suppressed", f.name))
                    } else if st.feature_body_names(id.0).is_empty() {
                        Some(format!("`{}` currently has no bodies", f.name))
                    } else {
                        None
                    }
                })
                .collect();
            if reasons.is_empty() { None } else { Some(reasons.join("; ")) }
        } else {
            None
        };
        let msg = match detail {
            Some(why) => format!("{base}: {why}"),
            None => base,
        };
        return Err(bad(cmd, msg));
    }
    let count = match p.get("count") {
        None | Some(Value::Null) => 3,
        Some(value) => value
            .as_u64()
            .filter(|count| (1..=64).contains(count))
            .and_then(|count| usize::try_from(count).ok())
            .ok_or_else(|| bad(cmd, "`count` must be an integer from 1 to 64"))?,
    };
    let state = s.model.state();
    for name in &resolved {
        let body = state.body(name).ok_or_else(|| bad(cmd, format!("body `{name}` does not exist")))?;
        if s.doc.model_body_component(body) != s.active_component {
            return Err(bad(cmd, format!("body `{name}` does not belong to the active component")));
        }
    }
    let clearance = match p.get("clearance") {
        None | Some(Value::Null) => "0".into(),
        Some(_) => req_expr(cmd, p, "clearance")?,
    };
    let edge_offset = match p.get("edge_offset") {
        None | Some(Value::Null) => None,
        Some(_) => Some(req_expr(cmd, p, "edge_offset")?),
    };
    for (key, length) in std::iter::once(("clearance", &clearance)).chain(edge_offset.as_ref().map(|length| ("edge_offset", length))) {
        check_expr(s, length, Kind::Length, cmd, key)?;
        let value = built_length(s, length).map_err(|err| bad(cmd, format!("{key}: {err}")))?;
        if !value.is_finite() || value < 0.0 {
            return Err(bad(cmd, format!("{key} must be a non-negative length")));
        }
    }
    let inverted = match p.get("inverted") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err(bad(cmd, "`inverted` must be true or false")),
    };
    let features_first = match p.get("features_first") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value && !body_features.is_empty(),
        Some(_) => return Err(bad(cmd, "`features_first` must be true or false")),
    };
    add_feature(
        s,
        p,
        FeatureKind::FingerJoint {
            bodies: bodies.into_iter().map(BodyName).collect(),
            body_features,
            features_first,
            count,
            clearance,
            inverted,
            edge_offset,
        },
    )
}

/// `solid.move`. Welded parts move as one (#24180): a move of bodies that are not copied takes
/// every body welded to them along, in the same feature, and its reply's `note` names them.
fn move_bodies(s: &mut Session, p: &Value) -> Result<Value> {
    let mut reply = match with_welded(s, p, "moved") {
        Some((welded, note)) => {
            let mut reply = move_bodies_as_given(s, &welded)?;
            add_note(&mut reply, &note);
            reply
        }
        None => move_bodies_as_given(s, p)?,
    };
    // Accepted as before, but said: a misspelt key (`to` for `translate`) reads as no movement.
    if p.get("copy").and_then(Value::as_bool) != Some(true)
        && ["translate", "angle", "matrix"].iter().all(|key| p.get(key).is_none_or(Value::is_null))
    {
        add_warning(&mut reply, "nothing moved: the call gives no `translate`, `angle` or `matrix`");
    }
    Ok(reply)
}

/// Adds `warning` to a feature reply's `warning`, after any it has.
fn add_warning(reply: &mut Value, warning: &str) {
    let Some(out) = reply.as_object_mut() else { return };
    let warning = match out.get("warning").and_then(Value::as_str) {
        Some(had) if !had.is_empty() => format!("{had}; {warning}"),
        _ => warning.to_owned(),
    };
    out.insert("warning".into(), Value::from(warning));
}

/// The bodies a `solid.move` or `solid.align` of `p` moves, by name: those `bodies` lists and
/// those of its `body_features`. None where `body_features` can't be read, which the command
/// refuses itself.
pub(crate) fn moved_body_names(s: &Session, p: &Value) -> Option<Vec<String>> {
    let given = crate::params::name_entries(p.get("bodies"));
    let bodies: Vec<String> = given.iter().filter_map(Value::as_str).map(str::to_owned).collect();
    let features = feature_body_refs(s, p, "body_features", "solid.move").ok()?;
    Some(resolved_body_names(s, &bodies, &features))
}

/// `p` (a `solid.move` or `solid.align`) with the bodies welded to those it moves added, and the
/// note that says so (`done`: what happened to them); none when it copies or nothing is welded
/// to them. Only bodies of the model as shown are added: a weld's lost part is not.
pub(crate) fn with_welded(s: &Session, p: &Value, done: &str) -> Option<(Value, String)> {
    if s.doc.welds.is_empty() || p.get("copy").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let given = crate::params::name_entries(p.get("bodies"));
    let bodies = moved_body_names(s, p)?;
    let world = s.world_state().ok()?;
    let welded: Vec<(String, u64)> = s.doc.welded_to(&bodies).into_iter().filter(|(b, _)| world.body(b).is_some()).collect();
    if welded.is_empty() {
        return None;
    }
    // The entries stay as given, so the command still refuses one that is no name.
    let mut list = given.to_vec();
    list.extend(welded.iter().map(|(b, _)| Value::from(b.as_str())));
    let mut p = p.clone();
    p.as_object_mut()?.insert("bodies".into(), Value::Array(list));
    let weld = |id: u64| s.doc.welds.iter().find(|w| w.id == id).map(|w| w.name()).unwrap_or_default();
    let named: Vec<String> = welded.iter().map(|(b, id)| format!("`{b}` ({})", weld(*id))).collect();
    Some((p, format!("welded parts {done} with them, as one: {}", named.join(", "))))
}

/// Adds `note` to a feature reply's `note`, after any it has.
pub(super) fn add_note(reply: &mut Value, note: &str) {
    let Some(out) = reply.as_object_mut() else { return };
    let note = match out.get("note").and_then(Value::as_str) {
        Some(had) if !had.is_empty() => format!("{had}; {note}"),
        _ => note.to_owned(),
    };
    out.insert("note".into(), Value::from(note));
}

/// A body in a feature's list, with what tells two picks of one body apart: the placement a
/// Pattern or Mirror copies it from, or the frame a copying Move captured. Empty where the list
/// has only names.
type BodyPick<'a> = (&'a str, Vec<u64>);

/// Each of `bodies` with its entry of `from`, which counts only with one entry per body.
fn body_picks<'a, B: AsRef<str>>(bodies: &'a [B], from: &[Vec<u64>]) -> Vec<BodyPick<'a>> {
    let from = if from.len() == bodies.len() { from } else { &[] };
    bodies.iter().enumerate().map(|(i, b)| (b.as_ref(), from.get(i).cloned().unwrap_or_default())).collect()
}

/// Frames as [`BodyPick`] compares them.
fn frame_keys(frames: &[solidcraft_doc::Mat]) -> Vec<Vec<u64>> {
    frames.iter().map(|m| m.iter().flatten().map(|v| v.to_bits()).collect()).collect()
}

/// The bodies a feature acts on once for each time they are listed. Empty for other features.
fn acted_on(kind: &FeatureKind) -> Vec<BodyPick<'_>> {
    match kind {
        FeatureKind::Move { bodies, copy_frames, .. } => body_picks(bodies, &frame_keys(copy_frames)),
        FeatureKind::Pattern { bodies, placements, .. } | FeatureKind::Mirror { bodies, placements, .. } => body_picks(bodies, placements),
        FeatureKind::Scale { bodies, .. }
        | FeatureKind::Align { bodies, .. }
        | FeatureKind::Thicken { bodies, .. }
        | FeatureKind::Stitch { bodies, .. } => body_picks(bodies, &[]),
        _ => Vec::new(),
    }
}

/// Refuses `picks` that list one body twice at one placement (#41338): the feature would act on it
/// twice. `saved` is the feature an edit changes: a list it was saved with stays, so a design made
/// before this check keeps its shape and its other values can still be edited.
fn refuse_listed_twice(cmd: &str, picks: &[BodyPick<'_>], saved: Option<&FeatureKind>) -> Result<()> {
    if saved.is_some_and(|saved| acted_on(saved) == picks) {
        return Ok(());
    }
    let mut seen = std::collections::BTreeSet::new();
    match picks.iter().find(|pick| !seen.insert(*pick)) {
        Some((body, _)) => Err(bad(cmd, format!("body `{body}` was listed more than once"))),
        None => Ok(()),
    }
}

/// [`refuse_listed_twice`] for a feature as `timeline.edit` leaves it, `was` before the edit.
pub(crate) fn refuse_edit_listing_twice(was: &FeatureKind, now: &FeatureKind, cmd: &str) -> Result<()> {
    refuse_listed_twice(cmd, &acted_on(now), Some(was))
}

/// The feature Edit Feature is making again, as saved.
fn redefined(s: &Session) -> Option<&FeatureKind> {
    s.redefining.and_then(|id| s.doc.feature(id)).map(|feature| &feature.kind)
}

fn move_bodies_as_given(s: &mut Session, p: &Value) -> Result<Value> {
    let normalized = move_matrix_params(p)?;
    let p = normalized.as_ref().unwrap_or(p);
    let cmd = "solid.move";
    if p.get("tolerance").is_some() {
        return Err(bad(cmd, "tolerance requires matrix"));
    }
    // Validate before choosing the body-feature or multi-placement route.
    point_param(s, p, "translate", cmd)?;
    point_param(s, p, "origin", cmd)?;
    if let Some(v) = p.get("axis") {
        let a = direction3(v).ok_or_else(|| bad(cmd, "axis must be a finite non-zero [x, y, z]"))?;
        if a.normalized().is_none() {
            return Err(bad(cmd, "axis must be non-zero"));
        }
    }
    if p.get("angle").is_some() {
        let a = req_expr(cmd, p, "angle")?;
        check_expr(s, &a, Kind::Angle, cmd, "angle")?;
    }
    if p.get("copy").is_some_and(|v| !v.is_boolean()) {
        return Err(bad(cmd, "copy must be a boolean"));
    }
    // Before the move is split by frame or run on placements. Two placements of one body still
    // have the two names they were picked by here, except in a copy, which is checked where its
    // frames are captured (`frames::to_local`).
    if !bool_(p, "copy").unwrap_or(false) {
        refuse_listed_twice(cmd, &body_picks(&string_list(cmd, p, "bodies")?, &[]), redefined(s))?;
    }
    let body_features = feature_body_refs(s, p, "body_features", cmd)?;
    if !body_features.is_empty() && copied_components(p)?.is_some() {
        return Err(bad(cmd, "cannot combine `body_features` with component `occurrences` in one move"));
    }
    if body_features.is_empty() {
        // Components and placements, and bodies in several frames, share one point, which stays
        // where it is given.
        let pinned = || {
            let mut q = p.clone();
            if let Some(o) = q.as_object_mut() {
                o.remove("follow_bodies");
            }
            q
        };
        if let Some(paths) = copied_components(p)? {
            return copy_components(s, &pinned(), paths);
        }
        if let Some(plan) = crate::frames::placements_moved(s, p) {
            return move_placements(s, &pinned(), plan);
        }
        // Bodies in differently placed frames: one Move feature per frame, each moving its bodies
        // by the world vector and turn mapped into that frame (#9660).
        if let Some(moves) = crate::frames::split_move(s, &pinned())? {
            return move_split(s, &moves);
        }
    }
    move_body_feature(s, p)
}

/// The moves of `frames::split_move`, in one step, with one reply: the features made, and the
/// bodies made, changed and removed by any of them.
fn move_split(s: &mut Session, moves: &[Value]) -> Result<Value> {
    let mut features = Vec::new();
    let mut lists: [(&str, Vec<Value>); 3] = [("created_bodies", Vec::new()), ("changed_bodies", Vec::new()), ("removed_bodies", Vec::new())];
    // The first feature's reply, which `feature` names: its name and warning go with it.
    let mut first = Value::Null;
    let (mut bodies, mut warnings) = (None, Vec::new());
    for p in &about_once(moves) {
        let reply = move_body_feature(s, p)?;
        features.push(reply.get("feature").cloned().unwrap_or(Value::Null));
        for (key, list) in &mut lists {
            for name in reply.get(*key).and_then(Value::as_array).into_iter().flatten() {
                if !list.contains(name) {
                    list.push(name.clone());
                }
            }
        }
        // Every body after the last move.
        bodies = reply.get("bodies").cloned();
        warnings.extend(reply.get("warning").and_then(Value::as_str).map(str::to_string));
        if first.is_null() {
            first = reply;
        }
    }
    if let Some(out) = first.as_object_mut() {
        out.insert("features".into(), Value::Array(features));
        for (key, list) in lists {
            out.insert(key.into(), Value::Array(list));
        }
        if let Some(bodies) = bodies {
            out.insert("bodies".into(), bodies);
        }
        // Each feature's warning: none is dropped for being another frame's.
        if !warnings.is_empty() {
            out.insert("warning".into(), Value::String(warnings.join(" ")));
        }
    }
    Ok(first)
}

/// The occurrence paths a copying move copies (`occurrences`, root first), `None` when it names
/// none. A component is only ever copied, so the move must set `copy`.
fn copied_components(p: &Value) -> Result<Option<Vec<Vec<u64>>>> {
    let cmd = "solid.move";
    let Some(list) = p.get("occurrences") else { return Ok(None) };
    let paths: Vec<Vec<u64>> = list
        .as_array()
        .into_iter()
        .flatten()
        .map(|path| path.as_array().and_then(|ids| ids.iter().map(Value::as_u64).collect::<Option<Vec<u64>>>()).filter(|ids| !ids.is_empty()))
        .collect::<Option<_>>()
        .ok_or_else(|| bad(cmd, "`occurrences` must list occurrence paths, each a list of occurrence ids"))?;
    if paths.is_empty() || paths.len() > 1000 {
        return Err(bad(cmd, "`occurrences` must list 1…1000 occurrence paths"));
    }
    if p.get("copy").and_then(Value::as_bool) != Some(true) {
        return Err(bad(cmd, "`occurrences` are copied: set `copy` to true"));
    }
    Ok(Some(paths))
}

/// The origin and translation (mm), axis and turn (radians) of a move in the world.
fn world_move(s: &Session, p: &Value) -> Result<Value> {
    let cmd = "solid.move";
    let mut transform = json!({});
    for key in ["translate", "origin"] {
        if let Some(coords) = point_param(s, p, key, cmd)? {
            let values =
                coords.iter().map(|e| typed_value(&s.doc, e, Kind::Length).map_err(|e| bad(cmd, e.to_string()))).collect::<Result<Vec<_>>>()?;
            transform[key] = json!(values);
        }
    }
    if let Some(axis) = p.get("axis") {
        transform["axis"] = axis.clone();
    }
    if let Some(angle) = expr(p, "angle") {
        transform["angle"] = json!(typed_value(&s.doc, &angle, Kind::Angle).map_err(|e| bad(cmd, e.to_string()))?);
    }
    Ok(transform)
}

/// A copying move of components (`occurrences`, with `copy`): each picked placement's component is
/// copied as an independent component, as Paste New copies it (`component.paste_new`), placed where
/// the placement is; the copy then moves by the move's translation and turn in the world, as
/// `occurrence.move` moves a placement. That move is a Capture Position step after the copy's
/// features, so they build where the original's do and keep its shape (#42663). The bodies listed
/// are copied as bodies (see `move_body_feature`) in the same command, so the whole move is one
/// undo step.
fn copy_components(s: &mut Session, p: &Value, paths: Vec<Vec<u64>>) -> Result<Value> {
    let cmd = "solid.move";
    // Checked as numbers, then given as typed: the step keeps the expressions, as Move does.
    let mut transform = world_move(s, p)?;
    for key in ["translate", "origin"] {
        if let Some(typed) = point_param(s, p, key, cmd)? {
            transform[key] = json!(typed);
        }
    }
    if let Some(angle) = expr(p, "angle") {
        transform["angle"] = json!(angle);
    }
    let paste = super::find_command("component.paste_new").ok_or_else(|| EngineError::UnknownCommand("component.paste_new".into()))?;
    let mover = super::find_command("occurrence.move").ok_or_else(|| EngineError::UnknownCommand("occurrence.move".into()))?;
    // A component inside another one copied here comes with its parent's copy.
    let mut paths: Vec<Vec<u64>> = paths.into_iter().fold(Vec::new(), |mut out, path| {
        if !out.contains(&path) {
            out.push(path);
        }
        out
    });
    let all = paths.clone();
    paths.retain(|p| !all.iter().any(|q| q.len() < p.len() && p.starts_with(q)));
    // The bodies are given in the world; their own component's frame turns them, as a move of bodies
    // alone is turned, so they are mapped the same way, before any copy is made.
    let has_bodies = match p.get("bodies") {
        None => false,
        Some(Value::Array(bodies)) => !bodies.is_empty(),
        Some(_) => return Err(bad(cmd, "`bodies` must list bodies")),
    };
    let mut rest = p.clone();
    if let Some(object) = rest.as_object_mut() {
        object.remove("occurrences");
    }
    refuse_listed_twice(cmd, &body_picks(&string_list(cmd, &rest, "bodies")?, &[]), None)?;
    // Bodies in differently placed frames split by frame (`frames::split_move`, #9660), as a move of them alone does.
    let split = crate::frames::split_move(s, &rest)?;
    let bodies = if has_bodies && split.is_none() { Some(crate::frames::to_local(s, cmd, &rest)?.unwrap_or_else(|| rest.clone())) } else { None };
    let mut copies = Vec::new();
    for path in &paths {
        let Some(&source) = path.last() else { continue };
        let component =
            s.doc.occurrences.iter().find(|o| o.id == source).map(|o| o.component).ok_or_else(|| bad(cmd, "`occurrences` names no occurrence"))?;
        let made = paste.run_nested(s, &json!({"component": component, "occurrence": source, "path": path}))?;
        let copy = made.get("occurrence").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "the copy has no occurrence"))?;
        // The copy is placed by the same parent placement as its source.
        let mut at = path[..path.len() - 1].to_vec();
        at.push(copy);
        let mut q = transform.clone();
        q["occurrence"] = json!(copy);
        q["path"] = json!(at);
        q["space"] = json!("world");
        q["capture"] = json!(false);
        mover.run_nested(s, &q)?;
        copies.push(copy);
    }
    super::component::capture_moves_of(s, &copies)?;
    // The reply is a solid.move reply: the bodies' feature reply, with the copies made alongside.
    let mut out = match (split, bodies) {
        (Some(moves), _) => move_split(s, &moves)?,
        (None, Some(local)) => move_body_feature(s, &local)?,
        (None, None) => json!({}),
    };
    if let Some(object) = out.as_object_mut() {
        object.insert("occurrences".into(), json!(copies));
    }
    Ok(out)
}

/// Move repeated placements in world coordinates, and any root bodies in the same step.
fn move_placements(s: &mut Session, p: &Value, plan: crate::frames::PlacementMove) -> Result<Value> {
    // Carried and left constructions are applied by the body Move; placements moved alone have
    // none, so the lists would be dropped without a word.
    if plan.bodies.is_empty()
        && let Some(key) = ["carry", "leave"].into_iter().find(|k| p.get(*k).and_then(Value::as_array).is_some_and(|l| !l.is_empty()))
    {
        return Err(bad("solid.move", format!("`{key}` needs a body to move; it does not apply when only placements are moved")));
    }
    let transform = world_move(s, p)?;
    let spec = super::find_command("occurrence.move").ok_or_else(|| EngineError::UnknownCommand("occurrence.move".into()))?;
    let mut moved = Vec::new();
    for path in &plan.paths {
        let Some(&occurrence) = path.last() else { continue };
        let mut q = transform.clone();
        q["occurrence"] = json!(occurrence);
        q["path"] = json!(path);
        q["space"] = json!("world");
        // The bodies were named on purpose; a rigid group lifts the move to the grounded assembly
        // holding them (#31152), which stays grounded.
        q["move_grounded"] = json!(true);
        spec.run_nested(s, &q)?;
        moved.push(occurrence);
    }
    let mut out = json!({"placements": moved});
    if !plan.bodies.is_empty() {
        let mut rest = p.clone();
        rest["bodies"] = json!(plan.bodies);
        out["bodies"] = move_body_feature(s, &rest)?;
    }
    Ok(out)
}

/// The parts of a split move with the turn's `about` (#17974) kept by one part only: the one
/// that moves the edge's body (`about.body`), else the first. The parts run one after another, so
/// a later part would look for the edge where an earlier part has already moved it, and a Move
/// turning other bodies about an edge it doesn't move would follow that edge when it moves. The
/// other parts turn about the line they are given.
fn about_once(moves: &[Value]) -> Vec<Value> {
    let Some(about) = moves.iter().find_map(|p| p.get("about")) else { return moves.to_vec() };
    let holds = |p: &Value| {
        let body = about.get("body").and_then(Value::as_str);
        body.is_some_and(|b| p.get("bodies").and_then(Value::as_array).is_some_and(|l| l.iter().any(|n| n.as_str() == Some(b))))
    };
    let keeper = moves.iter().position(holds).unwrap_or(0);
    moves
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let mut p = p.clone();
            if i != keeper
                && let Some(o) = p.as_object_mut()
            {
                o.remove("about");
            }
            p
        })
        .collect()
}

/// The edge or round face of the model a move's turn is about (`about`, #17974), kept so the turn
/// follows it. It needs `axis` and `angle`: the edge gives the line the move turns about, `axis`
/// the sense of the turn, and with `origin` the line it turns about when the edge is not found.
fn move_turn_about(s: &Session, p: &Value, cmd: &str) -> Result<Option<solidcraft_doc::construct::GeoRef>> {
    let Some(v) = p.get("about") else { return Ok(None) };
    let Some((geo, ..)) = super::construct::model_axis_param(s, Some(v), cmd)? else {
        return Err(bad(cmd, "`about` must be {edge: [x,y,z], body?} or {face: [x,y,z], body?}"));
    };
    if p.get("axis").and_then(direction3).is_none() || p.get("angle").is_none() {
        return Err(bad(cmd, "`about` needs `axis` and `angle`"));
    }
    Ok(Some(geo))
}

/// What a turn about the bodies' own centre saves (`follow_bodies`): `origin` less the centre of
/// the exact bounding box of the bodies as they stand. None without a turn, for a turn about an
/// edge, which follows that edge, for an `origin` written with parameters, which goes where they
/// say, and for bodies with no exact box, whose turn stays about `origin`.
fn move_follows(
    s: &mut Session,
    p: &Value,
    bodies: &[String],
    body_features: &[solidcraft_doc::FeatureId],
    origin: Option<&solidcraft_doc::PointExpr>,
) -> Result<Option<[f64; 3]>> {
    let cmd = "solid.move";
    match p.get("follow_bodies") {
        None | Some(Value::Null | Value::Bool(false)) => return Ok(None),
        Some(Value::Bool(true)) => {}
        Some(_) => return Err(bad(cmd, "follow_bodies must be a boolean")),
    }
    let Some(origin) = origin else { return Err(bad(cmd, "`follow_bodies` needs `origin`")) };
    if expr(p, "angle").is_none() || p.get("about").is_some_and(|v| !v.is_null()) {
        return Ok(None);
    }
    if origin.iter().any(|e| !solidcraft_doc::expr::references(e).is_empty()) {
        return Ok(None);
    }
    let [x, y, z] = origin;
    let at = |e: &str| built_length(s, e).map_err(|err| bad(cmd, format!("origin: {err}")));
    let at = Vec3::new(at(x)?, at(y)?, at(z)?);
    // The bodies as every earlier step leaves them.
    s.flush_deferred_edits();
    let names: Vec<BodyName> = resolved_body_names(s, bodies, body_features).into_iter().map(BodyName).collect();
    Ok(solidcraft_doc::bodies_centre(&s.model.state(), &names, None).ok().map(|centre| (at - centre).into()))
}

fn move_body_feature(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.move";
    let bodies = string_list(cmd, p, "bodies")?;
    let body_features = feature_body_refs(s, p, "body_features", cmd)?;
    if bodies.is_empty() && body_features.is_empty() {
        return Err(bad(cmd, "`bodies` must list bodies"));
    }
    if !body_features.is_empty() {
        check_feature_body_frames(s, cmd, &bodies, &body_features, "moved")?;
    }
    let translate = point_param(s, p, "translate", cmd)?.unwrap_or_else(|| point_expr(Vec3::ZERO));
    let mut origin = point_param(s, p, "origin", cmd)?;
    let rotate_about = move_turn_about(s, p, cmd)?;
    let follows_bodies = move_follows(s, p, &bodies, &body_features, origin.as_ref())?;
    let copy = bool_(p, "copy").unwrap_or(false);
    // The command boundary captures these before instance names become definition names.
    let copy_frames: Vec<solidcraft_doc::Mat> = if copy && !bodies.is_empty() {
        let captured = p.get("_copy_frames").cloned().or_else(crate::frames::take_copy_frames);
        // Captured frames come with names checked as they were picked. Without them the names are
        // the bodies' own, each once.
        if captured.is_none() {
            refuse_listed_twice(cmd, &body_picks(&bodies, &[]), None)?;
        }
        captured
            .map(|v| serde_json::from_value(v).map_err(|_| bad(cmd, "invalid copy placements")))
            .transpose()?
            .unwrap_or_else(|| vec![solidcraft_doc::IDENTITY; bodies.len()])
    } else {
        Vec::new()
    };
    if !copy_frames.is_empty() && (copy_frames.len() != bodies.len() || copy_frames.iter().any(|m| !solidcraft_doc::valid_transfer_matrix(m))) {
        return Err(bad(cmd, "invalid copy placements"));
    }
    let sources = if copy { resolved_body_names(s, &bodies, &body_features) } else { Vec::new() };
    // A turn about an edge keeps where that edge is, for when it is gone: without an `origin` it
    // would turn about the design's origin (#17974).
    if let (Some(about), None, Some(axis)) = (&rotate_about, &origin, p.get("axis").and_then(direction3)) {
        s.flush_deferred_edits();
        let names: Vec<BodyName> = resolved_body_names(s, &bodies, &body_features).into_iter().map(BodyName).collect();
        origin = solidcraft_doc::move_turn_point(&s.doc, &s.model.state(), s.active_component, &names, about, axis).map(point_expr);
    }
    // The joints on the parts whose bodies move keep them where they are moved (#26624): the
    // refresh that adds the feature solves them.
    if !copy && !s.doc.assembly.joints.is_empty() {
        let moved_names = resolved_body_names(s, &bodies, &body_features);
        let st = s.model.state();
        let moved: Vec<u64> = st.bodies.iter().filter(|b| moved_names.contains(&b.name)).map(|b| s.doc.model_body_component(b)).collect();
        s.hold_after_body_move.extend(moved);
    }
    let reply = add_feature(
        s,
        p,
        FeatureKind::Move {
            bodies: bodies.iter().cloned().map(BodyName).collect(),
            body_features,
            translate,
            origin,
            rotate_axis: p.get("axis").and_then(direction3).map(Dir),
            rotate_about,
            angle: expr(p, "angle"),
            copy,
            copy_frames,
            carry: construction_ids(s, cmd, p, "carry")?,
            leave: construction_ids(s, cmd, p, "leave")?,
            follows_bodies,
        },
    );
    // A Move that was refused leaves no hold for a later refresh.
    s.hold_after_body_move.clear();
    let reply = reply?;
    if copy && !sources.is_empty() {
        copy_keeps_appearance(s, &reply, &sources, cmd)?;
        super::print_face::copies_keep_print_faces(s, &reply, &sources);
    }
    Ok(reply)
}

/// The construction features listed under `key` (names or feature ids), by id; empty when absent.
fn construction_ids(s: &Session, cmd: &str, p: &Value, key: &str) -> Result<Vec<solidcraft_doc::FeatureId>> {
    let Some(list) = p.get(key) else { return Ok(Vec::new()) };
    let Some(list) = list.as_array() else { return Err(bad(cmd, format!("`{key}` must list construction features"))) };
    list.iter()
        .map(|v| {
            // A name is found as Document::resolve_feature_name finds it: an exact name before
            // the feature id the text reads as, so an axis named "12" is not feature 12.
            let f = match v {
                Value::Number(n) => n.as_u64().and_then(|id| s.doc.feature(id)),
                Value::String(name) => Some(s.doc.resolve_feature_name_in(name, s.active_component).map_err(|e| bad(cmd, format!("`{key}`: {e}")))?),
                _ => None,
            };
            match f {
                Some(f)
                    if matches!(
                        f.kind,
                        FeatureKind::ConstructionAxis { .. } | FeatureKind::ConstructionPoint { .. } | FeatureKind::ConstructionPlane { .. }
                    ) =>
                {
                    Ok(solidcraft_doc::FeatureId(f.id))
                }
                _ => Err(bad(cmd, format!("`{key}`: {v} is not a construction feature"))),
            }
        })
        .collect()
}

/// A copy keeps the look and the material of the body it came from (#6423): the copy is the same
/// part in another place, so it looks the same. A feature makes the same number of copies of each
/// source (a Move copy one, a Pattern its count less one), the sources' copies together and in
/// the sources' order.
fn copy_keeps_appearance(s: &mut Session, reply: &Value, sources: &[String], cmd: &str) -> Result<()> {
    let id = reply.get("feature").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "the copy has no feature id"))?;
    copy_keeps_appearance_for(s, id, sources, None, &[], cmd)
}

/// Seed bodies whose copies inherit body-level appearance, edge visibility, and collision shape
/// from a copy feature (`Pattern`, `Mirror`, or `Move` copy). Empty for a Pattern or Mirror of
/// features: what each of its bodies is a copy of is read from the bodies ([`copy_pairs_for`]).
pub(crate) fn copy_sources_of(s: &Session, feature_id: Option<u64>, kind: &FeatureKind) -> Option<Vec<String>> {
    match kind {
        FeatureKind::Pattern { bodies, components, occurrences, join, .. }
            if !bodies.is_empty() && components.is_empty() && occurrences.is_empty() && (!*join || bodies.len() == 1) =>
        {
            Some(solidcraft_doc::plain(bodies))
        }
        FeatureKind::Mirror { bodies, combine, .. } if !bodies.is_empty() && (!*combine || bodies.len() == 1) => Some(solidcraft_doc::plain(bodies)),
        FeatureKind::Move { bodies, body_features, copy: true, .. } if !bodies.is_empty() || !body_features.is_empty() => {
            if body_features.is_empty() {
                Some(solidcraft_doc::plain(bodies))
            } else {
                let st = feature_id.map_or_else(|| s.model.state(), |id| s.model.state_before(id));
                let placed_names: Option<Vec<String>> = (!s.doc.occurrences.is_empty() && bodies.iter().any(|b| st.body(&b.0).is_none()))
                    .then(|| s.doc.body_frames_with_source(&st).into_iter().map(|(w, ..)| w).collect());
                let mut out: Vec<String> = Vec::with_capacity(bodies.len() + body_features.len());
                for b in bodies {
                    let exists = st.body(&b.0).is_some() || placed_names.as_ref().is_some_and(|p| p.iter().any(|w| w == &b.0));
                    if exists && !out.iter().any(|n| n == &b.0) {
                        out.push(b.0.clone());
                    }
                }
                for id in body_features {
                    if s.doc.feature(id.0).is_some_and(|f| !f.suppressed) {
                        for name in st.feature_body_names(id.0) {
                            if !out.iter().any(|n| n == name) {
                                out.push(name.to_string());
                            }
                        }
                    }
                }
                (!out.is_empty()).then_some(out)
            }
        }
        FeatureKind::Pattern { .. } | FeatureKind::Mirror { .. } if kind.repeats_features() => Some(Vec::new()),
        _ => None,
    }
}

/// Pair each copy body made by feature `id` with its seed body name in `sources`, reading the
/// feature's own evaluation result (so later features that consume or join a copy do not break
/// alignment) and skipping sources the pattern left out. A body made by a Pattern or Mirror of
/// features is paired with the body it is a copy of, or with an empty name when that is not known.
pub(crate) fn copy_pairs_for(s: &Session, id: u64, sources: &[String]) -> Option<Vec<(String, String)>> {
    let state = s.model.result(id).filter(|r| r.error.is_none() && !r.skipped).map(|r| r.state.clone()).unwrap_or_else(|| s.model.state());
    if s.doc.feature(id).is_some_and(solidcraft_doc::Feature::repeats_features) {
        let made = state.bodies.iter().filter(|b| b.feature == id && b.split_from.is_none());
        return Some(made.map(|b| (b.name.clone(), b.copied_from.clone().map(|(from, _)| from).unwrap_or_default())).collect());
    }
    let left_out = state.pattern_left_out(id);
    let active_sources: Vec<&String> = sources.iter().enumerate().filter(|(i, _)| !left_out.contains(i)).map(|(_, src)| src).collect();
    let copies: Vec<String> = state.bodies.iter().filter(|b| b.feature == id).map(|b| b.name.clone()).collect();
    if let Some(layout) = state.pattern_body_layout(id) {
        return copies.into_iter().zip(layout.sources()).map(|(copy, source)| Some((copy, sources.get(source)?.clone()))).collect();
    }
    let each = copies.len().checked_div(active_sources.len()).filter(|each| *each > 0 && each * active_sources.len() == copies.len())?;
    let mut pairs = Vec::with_capacity(copies.len());
    for (source, group) in active_sources.into_iter().zip(copies.chunks(each)) {
        for copy in group {
            pairs.push((copy.clone(), source.clone()));
        }
    }
    Some(pairs)
}

/// Copy each source body's body-level appearance and collision shape onto its copies created by
/// feature `id`. Physical material is inherited dynamically via
/// [`solidcraft_doc::Document::resolved_body_material`], so copies only carry an entry in
/// `doc.materials` when explicitly overridden; re-seeding a copy clears any stale override from
/// its previous seed so it and its downstream copies inherit from the new seed. `stored` are the
/// names the feature had stored before its edit: a copy of such a name is back, not new.
pub(super) fn copy_keeps_appearance_for(
    s: &mut Session,
    id: u64,
    sources: &[String],
    previous_sources: Option<&std::collections::HashMap<String, String>>,
    stored: &[String],
    cmd: &str,
) -> Result<()> {
    let Some(pairs) = copy_pairs_for(s, id, sources) else {
        return Err(bad(cmd, "the copy did not make the same number of bodies for each body it copied"));
    };
    let mut appearance_changes: Vec<(String, Option<solidcraft_doc::appearance::Look>)> = Vec::new();
    for (copy, source) in pairs.into_iter().filter(|(_, source)| !source.is_empty()) {
        // A copy whose source was not known before keeps what was set on it.
        let same_source = previous_sources.and_then(|prev| prev.get(&copy)).is_some_and(|old| old == &source || old.is_empty());
        if !same_source {
            if let Some(tint) = s.doc.identification_body(&source) {
                s.doc_mut().identification.bodies.insert(copy.clone(), tint);
            } else if s.doc.identification_body(&copy).is_some() {
                s.doc_mut().identification.bodies.remove(&copy);
            }
            let previous_look = s.doc.appearances.bodies.get(&copy).cloned();
            let next_look = s.doc.appearances.bodies.get(&source).cloned();
            if let Some(look) = &next_look {
                if previous_look.as_ref() != Some(look) {
                    s.doc_mut().appearances.bodies.insert(copy.clone(), look.clone());
                    appearance_changes.push((copy.clone(), previous_look));
                }
            } else if previous_look.is_some() {
                s.doc_mut().appearances.bodies.remove(&copy);
                appearance_changes.push((copy.clone(), previous_look));
            }
        }
        // A new copy, or one whose source changed, takes the source's visual style, edge lines,
        // triangle edges and mass setting. A copy rebuilt from the same body keeps its overrides.
        if !same_source {
            // A copy of another body now has that one's plastic rule, or none.
            if previous_sources.is_some_and(|prev| prev.contains_key(&copy)) {
                match s.doc.plastic.assigned.get(&source).cloned() {
                    Some(rule) => s.doc_mut().plastic.assigned.insert(copy.clone(), rule),
                    None => s.doc_mut().plastic.assigned.remove(&copy),
                };
            } else if !stored.contains(&copy) {
                take_plastic_rule(s, &copy, &source);
            }
            let mass = s.doc.mass_choice(&source);
            s.doc_mut().set_mass_choice(&copy, mass);
            if let Some(style) = s.doc.body_visual_styles.get(&source).copied() {
                s.doc_mut().body_visual_styles.insert(copy.clone(), style);
            } else {
                s.doc_mut().body_visual_styles.remove(&copy);
            }
            if s.doc.edgeless_bodies.contains(&source) {
                s.doc_mut().edgeless_bodies.insert(copy.clone());
            } else {
                s.doc_mut().edgeless_bodies.remove(&copy);
            }
            if s.doc.triangle_edge_bodies.contains(&source) {
                s.doc_mut().triangle_edge_bodies.insert(copy.clone());
            } else {
                s.doc_mut().triangle_edge_bodies.remove(&copy);
            }
        }
        if !same_source && s.doc.materials.contains_key(&copy) {
            s.doc_mut().materials.remove(&copy);
        }
        if !same_source && let Some(shape) = s.doc.collision_shapes.get(&source).copied() {
            s.doc_mut().collision_shapes.insert(copy, shape);
        }
    }
    if !appearance_changes.is_empty() {
        let refs: Vec<(&str, Option<solidcraft_doc::appearance::Look>)> =
            appearance_changes.iter().map(|(name, old)| (name.as_str(), old.clone())).collect();
        s.doc_mut().propagate_copy_appearances(&refs);
    }
    Ok(())
}

fn source_features(s: &Session, p: &Value, cmd: &str) -> Result<Vec<solidcraft_doc::FeatureId>> {
    let keys = name_or_id_values(cmd, p, "features")?;
    if keys.is_empty() {
        return Err(bad(cmd, "`features` must list features to copy"));
    }
    // Names stay input only: the feature stores its seeds by id (#1134), resolved the way
    // evaluation used to resolve them (a shared sketch name does not win over the geometry).
    // The seed is found in the component that asks for it, since a name belongs to the
    // component that holds the feature (#11258). A number is an id, as in the timeline's commands.
    keys.iter()
        .map(|key| match key.as_str() {
            Some(name) => s.doc.seed_feature_in(name, s.active_component).map(|f| f.id.into()).map_err(|e| bad(cmd, e.to_string())),
            None => super::edit::feature_id(s, Some(key), cmd).map(Into::into),
        })
        .collect()
}

/// An axis line from its parameter, with what it follows: an edge or round face of the model
/// ({edge|face: [x,y,z]}), a sketch line ({sketch, curve}) or a construction axis by name
/// ([`named_axis_line`]).
fn axis_line(
    s: &Session,
    p: &Value,
    cmd: &str,
) -> Result<(Vec3, Vec3, Option<solidcraft_doc::construct::GeoRef>, Option<solidcraft_doc::FeatureId>)> {
    if let Some((geo, o, d)) = super::construct::model_axis_param(s, p.get("axis"), cmd)? {
        return Ok((o, d, Some(geo), None));
    }
    if p.get("axis").is_some_and(super::construct::is_sketch_curve_ref) {
        let line = super::construct::geo(s, p.get("axis"), cmd, "axis")?;
        let (origin, dir) = solidcraft_doc::construct::model_axis_in(Some(&s.doc), &*s.world_state()?, &line, 0)
            .map_err(|e: solidcraft_doc::DocError| bad(cmd, format!("`axis`: {e}")))?;
        return Ok((origin, dir, Some(line), None));
    }
    named_axis_line(s, p, cmd)
}

/// An axis line from `axis`: X, Y, Z, a construction axis by name, a component origin axis (its
/// datum, followed) or {origin, dir}. A construction axis comes back where it is now, with its
/// name; a component origin axis with the datum that finds it again on each evaluation.
fn named_axis_line(
    s: &Session,
    p: &Value,
    cmd: &str,
) -> Result<(Vec3, Vec3, Option<solidcraft_doc::construct::GeoRef>, Option<solidcraft_doc::FeatureId>)> {
    // A construction or origin axis also comes as the design stores it (#32840).
    let stored = p.get("axis").and_then(super::construct::stored_axis_key);
    if stored.is_none()
        && let Some(o @ Value::Object(_)) = p.get("axis")
    {
        let (origin, dir) = axis_line_object(o).map_err(|why| bad(cmd, why))?;
        return Ok((origin, dir, None, None));
    }
    let Some(a) = stored.as_deref().or_else(|| str_(p, "axis")) else { return Err(bad(cmd, "`axis` is required")) };
    // The world axes keep the precedence they always had: X, Y and Z name the design's axes
    // before a construction axis answers to the same letters (an older design can hold one
    // named `x`, and a case-only match must not take them) (#7313 review).
    match a.to_ascii_uppercase().as_str() {
        "X" => return Ok((Vec3::ZERO, Vec3::X, None, None)),
        "Y" => return Ok((Vec3::ZERO, Vec3::Y, None, None)),
        "Z" => return Ok((Vec3::ZERO, Vec3::Z, None, None)),
        _ => {}
    }
    // Found once by its id or name, and kept by its id (#28953).
    if let Some(axis) = construction_axis(s, a, cmd)? {
        let (_, _, origin, dir) = crate::view::construction_axes(s)
            .into_iter()
            .find(|(id, ..)| *id == axis.id)
            .ok_or_else(|| bad(cmd, format!("construction axis `{a}` has no geometry: fix its definition first")))?;
        return Ok((origin, dir, None, Some(axis.id.into())));
    }
    if let Some(datum) = crate::origins::datum(a).filter(|d| matches!(d.item, DatumItem::X | DatumItem::Y | DatumItem::Z)) {
        let (origin, dir) = s.origin_axis(a).ok_or_else(|| bad(cmd, format!("no axis `{a}`")))?;
        return Ok((origin, dir, Some(solidcraft_doc::construct::GeoRef::Datum { datum }), None));
    }
    Err(bad(cmd, "axis must be X, Y, Z, a construction axis, {origin, dir}, {edge|face: [x,y,z]} or {sketch, curve}"))
}

/// An axis line `{origin?, dir}` as [`named_axis_line`] reads it: the origin (default: the
/// origin) and the unit direction.
pub(crate) fn axis_line_object(o: &Value) -> std::result::Result<(Vec3, Vec3), &'static str> {
    let origin = match o.get("origin") {
        None => Vec3::ZERO,
        Some(v) => vec3(v).ok_or("axis.origin must contain three finite numeric coordinates in millimetres")?,
    };
    let dir = o.get("dir").and_then(direction3).and_then(|d| d.normalized()).ok_or("axis needs a non-zero `dir`")?;
    Ok((origin, dir))
}

/// A mirror plane given by name is read where its plane is (a construction plane in its own
/// component's frame, an origin plane in the active component's), not in the frame of the
/// features it mirrors: put it into `target`, the frame the mirror is authored in, as an
/// explicit plane when the two frames differ.
fn mirror_plane_into(s: &Session, kind: &mut FeatureKind, target: &solidcraft_doc::Mat) {
    use solidcraft_doc::PlaneRef;
    let FeatureKind::Mirror { plane, .. } = kind else { return };
    let (source, found) = match &*plane {
        PlaneRef::Construction { feature, placement: None } => {
            let Some(f) = s.doc.feature(feature.0) else { return };
            let source =
                if f.component == s.active_component { s.active_component_frame() } else { s.placed_document().component_transform(f.component) };
            let state = s.model.state();
            let found = state.construct.iter().find(|c| c.feature == f.id).and_then(|c| match &c.geom {
                solidcraft_doc::construct::ConstructGeom::Plane(p) => Some(*p),
                _ => None,
            });
            (source, found)
        }
        PlaneRef::Origin { name } => (s.active_component_frame(), cad_values::Plane::named(name)),
        _ => return,
    };
    let alike = |a: &solidcraft_doc::Mat, b: &solidcraft_doc::Mat| a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() <= 1e-9);
    if alike(&source, target) {
        return;
    }
    let local = found.and_then(|p| {
        let inverse = solidcraft_doc::mat_inverse(target)?;
        solidcraft_doc::map_plane(&inverse, &solidcraft_doc::map_plane(&source, &p)?)
    });
    if let Some(local) = local {
        *plane = PlaneRef::Custom { plane: local };
    }
}

/// Whether a Circular Pattern made at the top level about a typed axis goes into the component
/// of its `features`, so its copies follow that component. It does when the sources are cuts or
/// joins (a primitive, extrude, revolve, or a hole) of one component and their copies can only
/// change that component's bodies: the result is then the same as at the top level, for the model
/// as it stands when the pattern is made. A pattern being edited stays where it is.
fn circular_pattern_belongs_to(s: &Session, p: &Value, kind: &FeatureKind, features: &[solidcraft_doc::FeatureId], owner: u64) -> bool {
    let FeatureKind::Pattern {
        pattern: solidcraft_doc::PatternKind::Circular { axis_ref: None, axis_feature: None, .. },
        bodies,
        components,
        occurrences,
        join: false,
        ..
    } = kind
    else {
        return false;
    };
    if s.active_component != 0 || owner == 0 || s.redefining.is_some() || features.is_empty() {
        return false;
    }
    if !(bodies.is_empty() && components.is_empty() && occurrences.is_empty()) {
        return false;
    }
    let none_given = |key: &str| string_list(UNKNOWN_COMMAND, p, key).is_ok_and(|v| v.is_empty());
    if !(none_given("participants") && none_given("targets")) {
        return false;
    }
    let state = s.model.state();
    let in_owner = |name: &str| state.body(name).is_some_and(|b| !b.envelope && b.component == owner);
    let mut names_nothing = false;
    for id in features {
        let Some(src) = s.doc.feature(id.0) else { return false };
        let (operation, targets): (&Operation, &[BodyName]) = match &src.kind {
            FeatureKind::Extrude { operation, targets, .. } | FeatureKind::Revolve { operation, targets, .. } => (operation, targets.as_slice()),
            FeatureKind::Box { operation, .. }
            | FeatureKind::Cylinder { operation, .. }
            | FeatureKind::Sphere { operation, .. }
            | FeatureKind::Torus { operation, .. }
            | FeatureKind::Cone { operation, .. }
            | FeatureKind::Wedge { operation, .. } => (operation, &[][..]),
            // A hole is a cut with no target field, only participants. One with a To Object or
            // reference edge measures from other bodies, which the reach test cannot judge.
            FeatureKind::Hole { to: None, to_ref: None, references, .. } if references.is_empty() => (&Operation::Cut, &[][..]),
            _ => return false,
        };
        if src.suppressed || src.component != owner || !matches!(operation, Operation::Cut | Operation::Join) {
            return false;
        }
        if !(targets.iter().all(|t| in_owner(&t.0)) && src.participants.iter().all(|n| in_owner(n))) {
            return false;
        }
        names_nothing |= targets.is_empty() && src.participants.is_empty();
    }
    // Naming nothing, the copies take the top level's own bodies if it has any, else `owner`'s.
    !names_nothing || !state.bodies.iter().any(|b| b.component == 0 && !b.envelope)
}

/// Add a mirror or pattern of `features`, in the component those features belong to. Its
/// geometry replays theirs in that component's own frame, so the plane, axis and directions have
/// to be in that frame too: a copy made from a placed component's features in another component
/// (the root, say) would otherwise build local geometry about a world plane or axis.
/// `kind` is in the world, or in the active component's frame when `frames` mapped it. Features
/// of two components are refused.
fn add_copy_of_features(
    s: &mut Session,
    p: &Value,
    mut kind: FeatureKind,
    features: &[solidcraft_doc::FeatureId],
    cmd: &str,
    captured_plane: bool,
) -> Result<Value> {
    let mut owners: Vec<u64> = features.iter().filter_map(|f| s.doc.feature(f.0)).map(|f| f.component).collect();
    owners.sort_unstable();
    owners.dedup();
    let owner = match owners.as_slice() {
        [] => s.active_component,
        [one] => *one,
        // Features of several components keep the replay's own mapping, as before.
        _ => return add_feature_in(s, p, kind, !captured_plane),
    };
    let in_owner = circular_pattern_belongs_to(s, p, &kind, features, owner);
    // The exception to the early return: components all standing at identity leave nothing to
    // re-express, yet a pattern that belongs in its component (#33678) must still go there, for
    // its axis to follow the component when it moves later.
    if !in_owner && !crate::frames::placed(s) {
        return add_feature_in(s, p, kind, !captured_plane);
    }
    if owner == s.active_component {
        // Authored in the active component's frame, where `frames` leaves a named plane as it is.
        let target = if crate::frames::mapped() { s.active_component_frame() } else { solidcraft_doc::IDENTITY };
        mirror_plane_into(s, &mut kind, &target);
        return add_feature_in(s, p, kind, !captured_plane);
    }
    // Only features that make bodies of their own are copied in their component's frame. A join,
    // cut or round acts on bodies that may belong to other components, which replay maps itself.
    let own_bodies = features.iter().all(|f| s.model.state().bodies.iter().any(|b| b.feature == f.0));
    if !own_bodies && !in_owner {
        return add_feature_in(s, p, kind, !captured_plane);
    }
    let owner_frame = s.placed_document().component_transform(owner);
    let to_owner = solidcraft_doc::mat_inverse(&owner_frame)
        .ok_or_else(|| bad(cmd, "the component holding the features to copy is in a singular frame, so the copy cannot be placed"))?;
    // From the frame the kind is in to the owner's.
    let from = if crate::frames::mapped() { s.active_component_frame() } else { solidcraft_doc::IDENTITY };
    let into_owner = solidcraft_doc::mat_mul(&to_owner, &from);
    // A pattern whose component stands at identity keeps its typed text (an axis origin written
    // with parameters).
    if !captured_plane && !(in_owner && solidcraft_doc::is_identity(&into_owner)) {
        let world_kind = in_owner.then(|| kind.clone());
        kind.transform_geometry(&into_owner);
        // An axis origin the evaluator accepts in the world can leave its range in the
        // component's frame (1e9 is the limit). Keep the pattern at the top level then, as before.
        if let Some(world_kind) = world_kind.filter(|_| !axis_origin_in_range(&kind)) {
            return add_feature_in(s, p, world_kind, true);
        }
        mirror_plane_into(s, &mut kind, &owner_frame);
    }
    let saved = (s.active_component, s.active_occurrence_path.take());
    s.active_component = owner;
    // A face attachment carries its author occurrence path as well as its
    // plane. Recapture in the new owner rather than just moving the plane.
    let reply = (|| {
        if captured_plane && let FeatureKind::Mirror { plane, .. } = &mut kind {
            let pick = p.get("plane").ok_or_else(|| bad(cmd, "missing mirror face"))?;
            *plane = super::sketch::face::capture(s, pick, cmd)?;
            super::sketch::face::capture_positions(s, plane)?;
        }
        add_feature_in(s, p, kind, false)
    })();
    (s.active_component, s.active_occurrence_path) = saved;
    reply
}

fn pattern_occurrences_of(s: &Session, reply: &Value) -> Vec<u64> {
    s.doc
        .feature(reply["feature"].as_u64().unwrap_or(0))
        .and_then(|f| match &f.kind {
            FeatureKind::Pattern { occurrences, .. } => Some(occurrences.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

/// Puts the occurrences a pattern of components placed in its `reply`, and when it placed none
/// for a reason, that reason as a warning: the copies are placed when the session refreshes,
/// which keeps the design as it was when they can't be, and says nothing.
fn placed_occurrences(s: &Session, reply: &mut Value) {
    let made = pattern_occurrences_of(s, reply);
    if made.is_empty() {
        let mut doc = (*s.doc).clone();
        let why = match solidcraft_doc::reconcile_component_patterns(&mut doc, &s.model.state()) {
            Ok(failed) => failed.iter().map(|(id, e)| format!("component pattern {}: {e}", id.0)).collect::<Vec<_>>().join("; "),
            Err(e) => e.to_string(),
        };
        if !why.is_empty() {
            append_reply_warning(reply, &format!("no copy was placed: {why}"));
        }
    }
    reply["occurrences"] = json!(made);
}

/// A pattern feature, or for `components`, a Pattern that places them again as occurrences.
/// Named components keep a managed Pattern so count changes rebuild placements (#12116), and so
/// do picked root-level placements, two of one component too (#29369, #34451), and placements in
/// one subassembly's first placement (#35218): the Pattern copies each component from the
/// placement picked. Other picked placements are placed once beside
/// themselves, and the reply says so.
fn finish_pattern(
    s: &mut Session,
    p: &Value,
    features: Vec<solidcraft_doc::FeatureId>,
    mut pattern: solidcraft_doc::PatternKind,
    ResolvedBodies { bodies, placements, warning }: ResolvedBodies,
) -> Result<Value> {
    let comps = string_list(UNKNOWN_COMMAND, p, "components")?;
    let paths = pattern_occurrences(p, "pattern (components)")?;
    if (!comps.is_empty() || !paths.is_empty())
        && matches!(&pattern, solidcraft_doc::PatternKind::Rectangular { distance1, distance2, .. }
            if *distance1 == solidcraft_doc::PatternDistance::CountTotal || *distance2 == solidcraft_doc::PatternDistance::CountTotal)
    {
        return Err(bad(RECTANGULAR_PATTERN, "Total Length is available for body and feature seeds, not components or placement paths"));
    }
    // `components` copies each component from its first placement and `occurrences` the
    // placements picked: given both, the picked placements were dropped without a word.
    if !comps.is_empty() && !paths.is_empty() {
        return Err(bad(
            "pattern",
            "give `components` (each copied from its first placement) or `occurrences` (the placements picked by their paths), not both",
        ));
    }
    let join = match p.get("join") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad("pattern", "`join` must be true or false"))?,
    };
    if join && !(comps.is_empty() && paths.is_empty()) {
        return Err(bad("pattern", "`join` joins bodies: a pattern of components places occurrences, which are not joined"));
    }
    let body_name_template = match p.get("body_name_template") {
        None | Some(Value::Null) => None,
        Some(Value::String(template)) if !template.trim().is_empty() => Some(template.clone()),
        Some(_) => return Err(bad("pattern", "body_name_template must be a nonempty string")),
    };
    if body_name_template.is_some() && (!comps.is_empty() || !paths.is_empty() || join) {
        return Err(bad("pattern", "body_name_template requires separate body copies (join: false)"));
    }
    let body_name_start = match p.get("body_name_start") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().ok_or_else(|| bad("pattern", "body_name_start must be an integer >= 0 within the u64 range"))?),
    };
    if body_name_template.is_some() && p.get("body_names").is_some_and(|v| !v.is_null()) {
        return Err(bad("pattern", "give either body_names or body_name_template, not both"));
    }
    let previous = s.redefining.and_then(|id| s.doc.feature(id)).map(|feature| &feature.kind);
    if let Some(previous) = previous {
        keep_path_pattern_placement(previous, &mut pattern);
    }
    // A new pattern blends its copies of a fillet or chamfer together (#27889); an edited one keeps
    // what it saved, so an older design's copies stay blended one by one and keep their face names.
    let blend_copies_together = previous.is_none_or(|k| matches!(k, FeatureKind::Pattern { blend_copies_together: true, .. }));
    if picks_faces(p) {
        return face_pattern(s, p, pattern, blend_copies_together);
    }
    if comps.is_empty() && paths.is_empty() {
        let is_comp_pattern = bodies.is_empty()
            && !features.is_empty()
            && s.doc.classify_pattern_features(&features, s.doc.marker).map_err(|e| bad("pattern", e.to_string()))?;
        if join && is_comp_pattern {
            return Err(bad("pattern", "`join` joins bodies: a pattern of components places occurrences, which are not joined"));
        }
        if body_name_template.is_some() && is_comp_pattern {
            return Err(bad("pattern", "body_name_template requires separate body copies (join: false)"));
        }
        // A pattern of a component pattern places occurrences, as a pattern of components does:
        // neither leaves one out.
        let skips_members = match &pattern {
            solidcraft_doc::PatternKind::Rectangular { skip_members, .. }
            | solidcraft_doc::PatternKind::Circular { skip_members, .. }
            | solidcraft_doc::PatternKind::Path { skip_members, .. } => !skip_members.is_empty(),
        };
        if is_comp_pattern && (!pattern.skips().is_empty() || skips_members) {
            let command = match &pattern {
                solidcraft_doc::PatternKind::Rectangular { .. } => RECTANGULAR_PATTERN,
                solidcraft_doc::PatternKind::Circular { .. } => CIRCULAR_PATTERN,
                solidcraft_doc::PatternKind::Path { .. } => PATH_PATTERN,
            };
            return Err(bad(command, "skipping instances is available for features and bodies"));
        }
        let copied = bodies.clone();
        let sources = features.clone();
        let mut kind = FeatureKind::Pattern {
            faces: Vec::new(),
            faces_body: None,
            body_name_template: body_name_template.clone(),
            body_name_start,
            features,
            pattern,
            bodies: bodies.into_iter().map(BodyName).collect(),
            placements,
            components: Vec::new(),
            occurrences: Vec::new(),
            seeds: Vec::new(),
            join,
            blend_copies_together,
        };
        let command = match &kind {
            FeatureKind::Pattern { pattern: solidcraft_doc::PatternKind::Rectangular { .. }, .. } => RECTANGULAR_PATTERN,
            FeatureKind::Pattern { pattern: solidcraft_doc::PatternKind::Circular { .. }, .. } => CIRCULAR_PATTERN,
            _ => PATH_PATTERN,
        };
        // an edited Pattern's Moves end at its own place in the timeline, as replay's do
        let copier = s.redefining.and_then(|id| s.doc.feature_index(id));
        normalize_pattern_exclusions(s, &mut kind, s.active_component, &s.model.state(), previous, command, true, copier)?;
        let mut reply = add_copy_of_features(s, p, kind, &sources, "pattern", false)?;
        if let Some(template) = body_name_template {
            reply["body_name_template"] = json!(template);
        }
        if let Some(start) = body_name_start {
            reply["body_name_start"] = json!(start);
        }
        // The pattern is added either way: when it made no copies (the feature failed to
        // evaluate) or an uneven number of them, there is nothing to tell the copies apart by
        // and they keep no look, as before. (Appearance copy from main.)
        if copied.is_empty() || !join || copied.len() == 1 {
            let _ = copy_keeps_appearance(s, &reply, &copied, "pattern");
        }
        if is_comp_pattern {
            placed_occurrences(s, &mut reply);
        }
        if let Some(note) = warning {
            append_reply_warning(&mut reply, &note);
        }
        return Ok(reply);
    }
    let cmd = "pattern (components)";
    // Placements picked for a new pattern that are each a root-level placement (two of one
    // component included, #34451), or all in one subassembly's first placement (#35218), are a pattern of those components, as the Pattern dialog sends
    // them (#22942): a timeline feature that keeps its name and places its copies from the
    // placements picked (its `seeds` name those that are not their component's first, and every
    // pick of a component picked twice), so they follow them when a joint moves them (#29369). A body or feature pattern redefined into one does too (#22942); an
    // edited pattern of components, given placements (as the Pattern window sends an edit of one
    // that copies from placements it names), copies from those, wherever the feature is (#34928).
    // A new pattern made with a component placed moved or turned active keeps no feature: it would
    // go into that component's frame, while the placements it copies are at the root.
    let at_root = || s.active_component == 0 || solidcraft_doc::is_identity(&s.active_component_frame());
    let edits_components = s.redefining.and_then(|id| s.doc.feature(id)).is_some_and(|f| s.doc.is_component_pattern(f.id));
    let picked = if comps.is_empty() && (edits_components || at_root()) { root_placements(&s.doc, &paths) } else { None };
    if comps.is_empty() {
        // A placement a linked subassembly keeps is that design's to place, picked by its path too.
        if let Some(why) = paths.iter().filter_map(|path| path.last()).find_map(|last| super::component_link::kept_occurrence_refusal(s, *last)) {
            return Err(bad(cmd, why));
        }
        shown_as_placed(s, paths.iter().map(|path| (format!("{path:?}"), path.as_slice())), cmd)?;
    }
    if !comps.is_empty() || picked.is_some() {
        // Picked placements past the most a design holds are refused before the feature is added,
        // as when they were placed once (each listing is placed once per copy): a pattern of them
        // was refused before, and a feature added would place nothing and only warn.
        // An edit places its copies in place of the ones the pattern has.
        if let Some((listed, _)) = &picked
            && !edits_components
            && let Ok(mats) = solidcraft_doc::pattern_matrices(&s.doc, &s.model.state(), &pattern)
            && s.doc.occurrences.len().saturating_add(listed.len().saturating_mul(mats.len())) > solidcraft_doc::MAX_OCCURRENCES
        {
            return Err(solidcraft_doc::DocError::Invalid("too many occurrences".into()).into());
        }
        let (mut components, seeds) = picked.unwrap_or_default();
        for c in &comps {
            // resolve_component (main): ambiguous names error; keep managed Pattern path (#12116).
            let id = s
                .doc
                .resolve_component(c)
                .map_err(|error| bad(cmd, error.to_string()))?
                .filter(|id| *id != 0)
                .ok_or_else(|| bad(cmd, format!("no component `{c}`")))?;
            if s.doc.occurrence_of(id).is_none() {
                return Err(bad(cmd, format!("component `{c}` has no occurrence")));
            }
            if let Some(why) = super::component_link::kept_occurrence_refusal(s, id) {
                return Err(bad(cmd, why));
            }
            components.push(id);
        }
        // Keep the count/spacing expressions as a Pattern feature so a parameter change rebuilds
        // the placements (#12116). Session::refresh reconciles the occurrences afterwards.
        let mut reply = add_feature(
            s,
            p,
            FeatureKind::Pattern {
                faces: Vec::new(),
                faces_body: None,
                body_name_template: None,
                body_name_start: None,
                features,
                pattern,
                bodies: Vec::new(),
                placements: Vec::new(),
                components,
                occurrences: Vec::new(),
                seeds,
                join: false,
                blend_copies_together,
            },
        )?;
        placed_occurrences(s, &mut reply);
        return Ok(reply);
    }
    // Any other placement picked by its path is placed again beside itself, in the component
    // holding it, moved as the pattern moves it in the world: so a part placed several times, or
    // inside a subassembly, is patterned from the placement picked, not from its first one.
    let mats = solidcraft_doc::pattern_matrices(&s.doc, &s.model.state(), &pattern)?;
    let mut made = Vec::new();
    // Every copy is a new placement: past the most a design holds, the last one is refused for
    // certain, so the pattern is refused before any is placed (as a pattern of components is).
    if s.doc.occurrences.len().saturating_add(paths.len().saturating_mul(mats.len())) > solidcraft_doc::MAX_OCCURRENCES {
        return Err(solidcraft_doc::DocError::Invalid("too many occurrences".into()).into());
    }
    // What each placement looks up in the whole design is gathered once, not for every copy.
    let mut batch = solidcraft_doc::OccurrenceBatch::new(&s.doc);
    for path in &paths {
        let lost = || bad(cmd, format!("no placement {path:?}"));
        let (last, parent_path) = path.split_last().ok_or_else(lost)?;
        let (parent, frame) = s.doc.path_placement(parent_path).ok_or_else(lost)?;
        let o = s.doc.occurrences.iter().find(|o| o.id == *last && o.parent == parent).cloned().ok_or_else(lost)?;
        let inverse = solidcraft_doc::mat_inverse(&frame).ok_or_else(|| bad(cmd, format!("the placement {path:?} is held in a singular frame")))?;
        for m in &mats {
            let moved = solidcraft_doc::mat_mul(&inverse, &solidcraft_doc::mat_mul(m, &frame));
            made.push(batch.add(s.doc_mut(), o.component, parent, solidcraft_doc::mat_mul(&moved, &o.transform))?);
        }
    }
    // Free copies of a part a Combine used up a body of place a copy of it of its own.
    let apart = place_used_parts_apart(s, cmd, &made, None)?;
    for o in &mut made {
        *o = PlacedApart::now(&apart, *o);
    }
    let mut reply = json!({"occurrences": made, "warning": PLACED_ONCE});
    if !apart.is_empty() {
        reply["independent"] =
            serde_json::to_value(apart.into_iter().map(|a| a.said).collect::<Vec<_>>()).map_err(|e| EngineError::Other(e.to_string()))?;
    }
    Ok(reply)
}

/// Why a pattern of picked placements made free copies instead of a pattern feature.
const PLACED_ONCE: &str = "the copies are placed once, as free placements: only a pattern of placements all in one \
     component (at the root, or inside a subassembly's first placement), none a copy another pattern places, made with no \
     component placed moved or turned active, is kept as a timeline feature, so no feature is made, `name` is not used, and \
     the copies do not follow the placements they copy when those move";

/// The components of `paths` when each is a root-level placement of its component and none is a
/// copy a pattern places, with the picked placements that are not their component's first (a
/// Pattern's `seeds`): a pattern of those components, copying each from the placement picked
/// (`reconcile_component_patterns`), places the same copies. A component picked twice (#34451) is
/// listed once for each pick, and each of its picks is a seed, in the order picked
/// ([`solidcraft_doc::Document::pattern_seed_at`]). A placement picked twice is copied once.
/// Placements inside a subassembly count too (#35218), when all of them are in one component and
/// are picked in its first placement, every occurrence on the way being its component's first:
/// the pattern places its copies in that component, through its first placement, as a pattern
/// of components does, and the copies picked in any other placement of it would differ.
/// `None` otherwise, or when there are none.
pub fn root_placements(doc: &solidcraft_doc::Document, paths: &[Vec<u64>]) -> Option<(Vec<u64>, Vec<u64>)> {
    let copies: std::collections::HashSet<u64> = doc
        .features
        .iter()
        .filter_map(|f| match &f.kind {
            FeatureKind::Pattern { occurrences, .. } => Some(occurrences.iter().copied()),
            _ => None,
        })
        .flatten()
        .collect();
    let first = |id: &u64| doc.occurrences.iter().find(|o| o.id == *id).and_then(|o| doc.occurrence_of(o.component)).is_some_and(|o| o.id == *id);
    let mut picked: Vec<(u64, u64)> = Vec::new();
    let mut holder = None;
    for path in paths {
        let (id, around) = path.split_last()?;
        let (parent, _) = doc.path_placement(around)?;
        let o = doc.occurrences.iter().find(|o| o.id == *id && o.parent == parent)?;
        if path.iter().any(|id| copies.contains(id)) || !around.iter().all(first) || *holder.get_or_insert(parent) != parent {
            return None;
        }
        if !picked.iter().any(|(placement, _)| placement == id) {
            picked.push((*id, o.component));
        }
    }
    let components: Vec<u64> = picked.iter().map(|(_, component)| *component).collect();
    let twice = |component: u64| components.iter().filter(|c| **c == component).count() > 1;
    let seeds = picked
        .iter()
        .filter(|(id, component)| twice(*component) || doc.occurrence_of(*component).map(|first| first.id) != Some(*id))
        .map(|(id, _)| *id)
        .collect();
    (!components.is_empty()).then_some((components, seeds))
}

/// The placements a pattern places again (`occurrences`: occurrence paths from the root, each a
/// list of occurrence ids), empty when it names none.
fn pattern_occurrences(p: &Value, cmd: &str) -> Result<Vec<Vec<u64>>> {
    let list = match p.get("occurrences") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(list) => list,
    };
    // Anything but a list is refused, not read as no placements: that would copy the bodies instead.
    let want = || bad(cmd, "`occurrences` must list occurrence paths, each a list of occurrence ids");
    let paths: Vec<Vec<u64>> = list
        .as_array()
        .ok_or_else(want)?
        .iter()
        .map(|path| path.as_array().and_then(|ids| ids.iter().map(Value::as_u64).collect::<Option<Vec<u64>>>()).filter(|ids| !ids.is_empty()))
        .collect::<Option<_>>()
        .ok_or_else(want)?;
    if paths.len() > 1000 {
        return Err(bad(cmd, "`occurrences` must list at most 1000 occurrence paths"));
    }
    Ok(paths)
}

/// The objects the pattern or mirror being edited already lists that are left out for now: an
/// earlier pattern skips that instance, or the feature that makes it is suppressed.
fn listed_and_left_out(s: &Session, st: &solidcraft_doc::ModelState) -> std::collections::BTreeSet<String> {
    let Some(f) = s.redefining.and_then(|id| s.doc.feature(id)) else { return std::collections::BTreeSet::default() };
    let (FeatureKind::Pattern { bodies, .. } | FeatureKind::Mirror { bodies, .. }) = &f.kind else { return std::collections::BTreeSet::default() };
    let missing = solidcraft_doc::missing_copied_bodies(&s.doc, st, f);
    let left_out = missing.iter().filter(|(_, why)| !matches!(why, solidcraft_doc::MissingBody::Gone));
    left_out.filter_map(|(k, _)| Some(bodies.get(*k)?.0.clone())).collect()
}

/// The objects of the pattern or mirror being edited, each with the placement saved for it, when
/// `names` lists one that is left out for now. Empty otherwise.
fn saved_picks_beside_left_out(s: &Session, names: &[String]) -> Vec<(String, Vec<u64>)> {
    let Some(FeatureKind::Pattern { bodies, placements, .. } | FeatureKind::Mirror { bodies, placements, .. }) =
        s.redefining.and_then(|id| s.doc.feature(id)).map(|f| &f.kind)
    else {
        return Vec::new();
    };
    let left_out = listed_and_left_out(s, &s.model.state());
    if !names.iter().any(|n| left_out.contains(n)) {
        return Vec::new();
    }
    bodies.iter().zip(placements).map(|(b, path)| (b.0.clone(), path.clone())).collect()
}

/// The bodies a mirror or pattern copies, the placement each was picked at, and any warning about
/// bare names that resolved to the first of several placements.
struct ResolvedBodies {
    bodies: Vec<String>,
    placements: Vec<Vec<u64>>,
    warning: Option<String>,
}

/// What a pattern copies: features (replayed), bodies (`bodies: [names]`), or components
/// (`components: [names]`, or `occurrences: [paths]` for particular placements, placed again as
/// occurrences). A body may be named as a placement of its part shows it (its world name, as the
/// view and the Browser name it, or explicitly qualified as `NAME (Occ:1)`): it is copied where
/// that placement shows it, as a mirror copies it.
fn pattern_sources(s: &Session, p: &Value, cmd: &str) -> Result<(Vec<solidcraft_doc::FeatureId>, ResolvedBodies)> {
    let empty = || ResolvedBodies { bodies: Vec::new(), placements: Vec::new(), warning: None };
    // Picked faces are read by `face_pattern`, with nothing else copied beside them.
    if picks_faces(p) {
        if cmd == PATH_PATTERN {
            return Err(bad(cmd, "Pattern on Path copies features, bodies or components: for faces use Rectangular or Circular Pattern"));
        }
        if !name_or_id_values(cmd, p, "features")?.is_empty()
            || !string_list(cmd, p, "bodies")?.is_empty()
            || !string_list(cmd, p, "components")?.is_empty()
            || !pattern_occurrences(p, cmd)?.is_empty()
        {
            return Err(bad(cmd, "give `faces`, or `features`, `bodies` or `components`, not both: make one pattern for each"));
        }
        return Ok((Vec::new(), empty()));
    }
    if !string_list(cmd, p, "components")?.is_empty() || !pattern_occurrences(p, cmd)?.is_empty() {
        return Ok((Vec::new(), empty()));
    }
    let bodies = string_list(cmd, p, "bodies")?;
    if bodies.is_empty() {
        return Ok((source_features(s, p, cmd)?, empty()));
    }
    let resolved = placed_bodies(s, bodies, cmd, KeepPlacement::Elsewhere)?;
    let st = s.model.state();
    let mut missing = resolved.bodies.iter().filter(|b| st.body(b).is_none()).peekable();
    if missing.peek().is_some() {
        // An edit sends the pattern's objects back as they are: one that is only left out for now
        // stays listed, and the pattern leaves it out until it is back (#37850).
        let listed = listed_and_left_out(s, &st);
        if let Some(b) = missing.find(|b| !listed.contains(b.as_str())) {
            return Err(bad(cmd, format!("no body `{b}`")));
        }
    }
    Ok((Vec::new(), resolved))
}

fn picks_faces(p: &Value) -> bool {
    p.get("faces").is_some_and(|v| !v.is_null())
}

/// The body the picked `faces` of a pattern are on, saved with them: `body` when given, else the
/// one body every pick lies on (`None` for a pick on several touching bodies or on none:
/// evaluation then takes the nearest). A pick by face name is on the body that name finds, as
/// [`super::face::face_ref`] finds its point; picks seen at one point in the frames of different
/// bodies are told apart by the order they were made in. Picks on two bodies are refused.
fn pattern_faces_body(s: &Session, p: &Value, faces: &[Vec3], cmd: &str) -> Result<Option<String>> {
    if let Some(body) = str_(p, "body") {
        return Ok(Some(body.to_string()));
    }
    let st = s.model.state();
    let refs = p.get("faces").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let mut found: Option<String> = None;
    for (k, &point) in faces.iter().enumerate() {
        let owner = match refs.get(k).and_then(Value::as_str) {
            Some(name) => solidcraft_doc::naming::locate_one(&st, None, name).ok().and_then(|hit| st.bodies.get(hit.body)).map(|b| b.name.clone()),
            None => {
                let nth = faces.iter().take(k).filter(|q| **q == point).count();
                let mut on = super::face::bodies_on_boundary_nth(&st, point, nth);
                on.pop().filter(|_| on.is_empty())
            }
        };
        let Some(name) = owner else { continue };
        match &found {
            Some(first) if *first != name => {
                let why = format!("the picked faces are on {first} and {name}: pick faces of one body, or make one pattern per body");
                return Err(bad(cmd, why));
            }
            _ => found = Some(name),
        }
    }
    let only = || match st.bodies.as_slice() {
        [body] => Some(body.name.clone()),
        _ => None,
    };
    Ok(found.or_else(only))
}

/// A Rectangular or Circular Pattern of the picked `faces`: what they close in is copied and cut
/// from, or joined to, their body.
fn face_pattern(s: &mut Session, p: &Value, pattern: solidcraft_doc::PatternKind, blend_copies_together: bool) -> Result<Value> {
    let cmd = match &pattern {
        solidcraft_doc::PatternKind::Rectangular { .. } => RECTANGULAR_PATTERN,
        _ => CIRCULAR_PATTERN,
    };
    for key in ["join", "body_name", "body_names", "body_name_template", "body_name_start"] {
        if p.get(key).is_some_and(|v| !v.is_null() && v.as_bool() != Some(false)) {
            return Err(bad(cmd, format!("`{key}` is for copied bodies: a pattern of faces changes one body and makes none")));
        }
    }
    let mut kind = FeatureKind::Pattern {
        body_name_template: None,
        body_name_start: None,
        features: Vec::new(),
        pattern,
        faces: Vec::new(),
        faces_body: None,
        bodies: Vec::new(),
        placements: Vec::new(),
        components: Vec::new(),
        seeds: Vec::new(),
        occurrences: Vec::new(),
        join: false,
        blend_copies_together,
    };
    // Directions and axes are still in the world. The face picks are not: `frames` has taken
    // them into their body's frame, so they join the feature after it is moved, and nothing
    // moves them again.
    super::component::to_active_frame(s, &mut kind);
    let _local = crate::frames::local_geometry();
    let points = face_points(s, p, cmd)?;
    let body = pattern_faces_body(s, p, &points, cmd)?;
    let picked = faces_body(s, p, &points);
    // A Circular Pattern made at the top level about a typed axis goes into the component of the
    // faces' body, so its copies follow that component, as a pattern of features does (#33678).
    let owner = body.as_deref().and_then(|name| s.model.state().body(name).filter(|b| !b.envelope).map(|b| b.component));
    let into = match owner {
        Some(owner) if owner != 0 => circular_faces_in_component(s, &mut kind, owner, cmd)?,
        _ => false,
    };
    if let FeatureKind::Pattern { faces, faces_body, .. } = &mut kind {
        *faces = points.into_iter().map(solidcraft_doc::FacePick).collect();
        *faces_body = body.map(BodyName);
    }
    let Some(owner) = owner.filter(|_| into) else { return add_face_feature(&picked, s, p, kind) };
    let saved = (s.active_component, s.active_occurrence_path.take());
    s.active_component = owner;
    // The axis is in the owner's frame now and the picks are in their body's: nothing moves again.
    let reply = add_feature_in(s, p, kind, false);
    (s.active_component, s.active_occurrence_path) = saved;
    match reply {
        Ok(out) => Ok(picked.warn(out)),
        Err(e) => Err(picked.explain(s, e)),
    }
}

/// Whether the face pattern `kind` (no picks yet) goes into component `owner`: a Circular Pattern
/// about a typed axis, made with the top level active and not being edited. Its axis is then put
/// in that component's frame.
fn circular_faces_in_component(s: &Session, kind: &mut FeatureKind, owner: u64, cmd: &str) -> Result<bool> {
    if s.active_component != 0 || s.redefining.is_some() {
        return Ok(false);
    }
    if !matches!(kind, FeatureKind::Pattern { pattern: solidcraft_doc::PatternKind::Circular { axis_ref: None, axis_feature: None, .. }, .. }) {
        return Ok(false);
    }
    let to_owner = solidcraft_doc::mat_inverse(&s.placed_document().component_transform(owner))
        .ok_or_else(|| bad(cmd, "the component holding the picked faces is in a singular frame, so the pattern cannot be placed"))?;
    // A component at identity keeps the typed text (an axis origin written with parameters).
    if solidcraft_doc::is_identity(&to_owner) {
        return Ok(true);
    }
    let mut moved = kind.clone();
    moved.transform_geometry(&to_owner);
    if !axis_origin_in_range(&moved) {
        return Ok(false);
    }
    *kind = moved;
    Ok(true)
}

/// Whether the typed origin of a circular pattern's axis is one the evaluator accepts: putting it
/// in a component's frame can take it past the limit (1e9).
fn axis_origin_in_range(kind: &FeatureKind) -> bool {
    let FeatureKind::Pattern { pattern: solidcraft_doc::PatternKind::Circular { origin, .. }, .. } = kind else { return true };
    let number = |e: &solidcraft_doc::Expr| e.trim().trim_end_matches("mm").trim().parse::<f64>().ok();
    !origin.iter().any(|e| number(e).is_some_and(|v| !(v.is_finite() && v.abs() < 1e9)))
}

fn pattern_rect(s: &mut Session, p: &Value) -> Result<Value> {
    let (features, pattern, bodies) = rectangular_pattern_input(s, p)?;
    // Timeline edits call the constructor directly. Its directions and picks are still in
    // world coordinates because this command has no frame mapping table entry.
    let _world = crate::frames::world_geometry();
    let second = matches!(pattern, solidcraft_doc::PatternKind::Rectangular { dir2: Some(_), .. });
    let mut reply = finish_pattern(s, p, features, pattern, bodies)?;
    // Copies asked for in a second direction that isn't given are left out: say so.
    if !second && expr(p, "count2").is_some_and(|c| solidcraft_doc::expr::eval_count(&c, &s.doc.param_values().0).is_ok_and(|n| n > 1.0)) {
        append_reply_warning(&mut reply, "`count2` not used: it needs `dir2`, as [x, y, z], so the pattern repeats in one direction");
    }
    Ok(reply)
}

/// Refuse copies left out of a pattern of components, as making one does: it places every copy, so
/// the edit would answer ok and leave nothing out. A design that already holds some can still have
/// its other fields edited.
pub(super) fn check_component_pattern_skips(s: &Session, id: u64, before: &FeatureKind, after: &FeatureKind, cmd: &str) -> Result<()> {
    use solidcraft_doc::{PatternAddress, PatternKind, PatternMember};
    fn exclusions(kind: &FeatureKind) -> Option<(&[PatternAddress], &[PatternMember])> {
        let FeatureKind::Pattern { pattern, .. } = kind else { return None };
        match pattern {
            PatternKind::Rectangular { skip, skip_members, .. }
            | PatternKind::Circular { skip, skip_members, .. }
            | PatternKind::Path { skip, skip_members, .. } => Some((skip, skip_members)),
        }
    }
    let (FeatureKind::Pattern { components, features, bodies, .. }, Some(new)) = (after, exclusions(after)) else { return Ok(()) };
    if (new.0.is_empty() && new.1.is_empty()) || exclusions(before).is_some_and(|old| old == new) {
        return Ok(());
    }
    let places_components = !components.is_empty()
        || bodies.is_empty() && s.doc.classify_pattern_features(features, s.doc.feature_index(id)).map_err(|e| bad(cmd, e.to_string()))?;
    if places_components {
        return Err(bad(cmd, "skipping instances is available for features and bodies"));
    }
    Ok(())
}

const RECTANGULAR_PATTERN: &str = "solid.pattern.rectangular";
const CIRCULAR_PATTERN: &str = "solid.pattern.circular";
const PATH_PATTERN: &str = "solid.pattern.path";

type PatternInput = (Vec<solidcraft_doc::FeatureId>, solidcraft_doc::PatternKind, ResolvedBodies);

/// Resolve command selectors against the unskipped source catalogue. Existing dormant
/// identities survive an edit, but a new selection must identify a current copy. `copier` is the
/// edited Pattern's timeline index (`None` for a new one), which bounds the Moves its seed follows.
#[allow(clippy::too_many_arguments)]
pub(super) fn normalize_pattern_exclusions(
    s: &Session,
    kind: &mut FeatureKind,
    component: u64,
    state: &solidcraft_doc::ModelState,
    previous: Option<&FeatureKind>,
    command: &str,
    world: bool,
    copier: Option<usize>,
) -> Result<()> {
    use solidcraft_doc::{PatternAddress, PatternKind, PatternMember, PatternMemberKey};
    fn exclusions(pattern: &PatternKind) -> (&[PatternAddress], &[PatternMember]) {
        match pattern {
            PatternKind::Rectangular { skip, skip_members, .. }
            | PatternKind::Circular { skip, skip_members, .. }
            | PatternKind::Path { skip, skip_members, .. } => (skip, skip_members),
        }
    }
    let FeatureKind::Pattern { pattern, .. } = kind else { return Ok(()) };
    let (skip, members) = exclusions(pattern);
    if skip.is_empty() && members.is_empty() {
        return Ok(());
    }
    let (skip, members) = (skip.to_vec(), members.to_vec());
    let previous = match previous {
        Some(FeatureKind::Pattern { pattern: old, .. }) if std::mem::discriminant(old) == std::mem::discriminant(pattern) => Some(exclusions(old)),
        _ => None,
    };
    let mut local = kind.clone();
    if world {
        let frame = s.active_component_frame();
        if !solidcraft_doc::is_identity(&frame) {
            let inv = solidcraft_doc::mat_inverse(&frame).ok_or_else(|| bad(command, "the component placement has no inverse"))?;
            local.transform_geometry(&inv);
        }
        if s.doc.units.trim() != "mm" {
            for (_, expr, unit) in local.inputs_mut() {
                *expr = s.doc.with_design_unit(expr, unit).into();
            }
        }
    }
    let FeatureKind::Pattern { features, pattern, bodies, placements, .. } = &local else {
        return Err(bad(command, "the selection is not a pattern"));
    };
    let catalogue = solidcraft_doc::pattern_member_catalogue_at(&s.doc, state, component, pattern, features, bodies, placements, copier)?;
    use std::collections::{BTreeMap, BTreeSet};
    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    enum Placement<'a> {
        Number(usize),
        Steps(&'a [solidcraft_doc::PatternStep]),
    }
    fn placement(address: &PatternAddress) -> Placement<'_> {
        match address {
            PatternAddress::Ordinal(number) => Placement::Number(*number),
            PatternAddress::Steps(steps) => Placement::Steps(steps),
        }
    }
    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    enum Member<'a> {
        Index(usize),
        Stable(&'a solidcraft_doc::PatternMemberIdentity),
    }
    fn member(key: &PatternMemberKey) -> Member<'_> {
        match key {
            PatternMemberKey::Index(index) => Member::Index(*index),
            PatternMemberKey::Stable(identity) => Member::Stable(identity),
        }
    }
    let by_number = catalogue.groups.iter().map(|choice| (choice.number, choice)).collect::<BTreeMap<_, _>>();
    let by_address = catalogue.groups.iter().map(|choice| (&choice.address, choice)).collect::<BTreeMap<_, _>>();
    let old_groups = previous.into_iter().flat_map(|(groups, _)| groups).collect::<BTreeSet<_>>();
    let old_members = previous.into_iter().flat_map(|(_, members)| members).collect::<BTreeSet<_>>();
    // Borrow identities: the catalogue can contain many copies of a multi-profile seed.
    // Lookups stay logarithmic without duplicating their curve-name vectors.
    let mut choices = BTreeMap::new();
    for choice in &catalogue.members {
        for address in [Placement::Number(choice.number), placement(&choice.member.0)] {
            for key in [Member::Index(choice.index), member(&choice.member.2)] {
                choices.entry((address, choice.member.1, key)).and_modify(|found| *found = None).or_insert(Some(choice));
            }
        }
    }
    let mut groups = Vec::new();
    for address in skip {
        let found = match &address {
            PatternAddress::Ordinal(number) => by_number.get(number),
            PatternAddress::Steps(_) => by_address.get(&address),
        };
        if let Some(choice) = found {
            groups.push(choice.address.clone());
        } else if old_groups.contains(&address) {
            groups.push(address);
        } else {
            return Err(bad(command, "`skip` names a placement that is not a current copy of this pattern"));
        }
    }
    let mut kept_members = Vec::new();
    for selection in members {
        match choices.get(&(placement(&selection.0), selection.1, member(&selection.2))) {
            Some(Some(choice)) => kept_members.push(choice.member.clone()),
            Some(None) => return Err(bad(command, "`skip_members` matches several nested copies; use the saved placement steps to select one")),
            None if old_members.contains(&selection) => kept_members.push(selection),
            None => {
                // A current copy of a source of this pattern that offers no members at all.
                let number = match &selection.0 {
                    PatternAddress::Ordinal(number) => by_number.get(number),
                    PatternAddress::Steps(_) => by_address.get(&selection.0),
                }
                .map(|choice| choice.number);
                let memberless = features.contains(&selection.1) && catalogue.members.iter().all(|c| c.member.1 != selection.1);
                if let (Some(number), true, Some(source)) = (number, memberless, s.doc.feature(selection.1.0)) {
                    // As `tool_keys` reads it: only these take members from sketch profiles.
                    use solidcraft_doc::FeatureKind as Source;
                    let split = match &source.kind {
                        Source::Extrude { sketch, thin: None, .. } | Source::Revolve { sketch, .. } | Source::Sweep { sketch, .. } => {
                            state.sketch(sketch.0).is_some_and(|sk| sk.profiles.iter().any(|p| p.whole_curve_boundaries().is_none()))
                        }
                        _ => false,
                    };
                    let why = if split {
                        ": its sketch profile is a region split by other sketch lines; draw the splitting lines as construction lines, make the region one closed outline, or"
                    } else {
                        ";"
                    };
                    return Err(bad(
                        command,
                        format!("`{}` in copy {number} has no single members to skip{why} skip the whole copy with `skip`", source.name),
                    ));
                }
                return Err(bad(command, "`skip_members` names a placement, source or member that is not a current copy of this pattern"));
            }
        }
    }
    // Keep group exclusions separate from individual identities.
    let FeatureKind::Pattern { pattern, .. } = kind else { return Err(bad(command, "the selection is not a pattern")) };
    match pattern {
        PatternKind::Rectangular { skip, skip_members, .. }
        | PatternKind::Circular { skip, skip_members, .. }
        | PatternKind::Path { skip, skip_members, .. } => {
            groups.sort_unstable();
            groups.dedup();
            kept_members.sort_unstable();
            kept_members.dedup();
            *skip = groups;
            *skip_members = kept_members;
        }
    }
    Ok(())
}

fn pattern_member_exclusions(s: &Session, p: &Value, cmd: &str) -> Result<Vec<solidcraft_doc::PatternMember>> {
    let parsed = p.get("skip_members").map(crate::params::pattern_skip_members).transpose().map_err(|why| bad(cmd, why))?.unwrap_or_default();
    let mut members = parsed
        .into_iter()
        .map(|item| {
            let source = if let Some(id) = item.source.as_u64() {
                solidcraft_doc::FeatureId(id)
            } else {
                let name = item.source.as_str().ok_or_else(|| bad(cmd, "the skipped source must be a feature name or ID"))?;
                solidcraft_doc::FeatureId(s.doc.seed_feature_in(name, s.active_component).map_err(|e| bad(cmd, e.to_string()))?.id)
            };
            Ok(solidcraft_doc::PatternMember(item.address, source, item.member))
        })
        .collect::<Result<Vec<_>>>()?;
    members.sort_unstable();
    members.dedup();
    Ok(members)
}

fn pattern_placement_exclusions(p: &Value, cmd: &str) -> Result<Vec<solidcraft_doc::PatternAddress>> {
    p.get("skip").map(pattern_skip).transpose().map_err(|why| bad(cmd, why)).map(Option::unwrap_or_default)
}

fn rectangular_pattern_input(s: &Session, p: &Value) -> Result<PatternInput> {
    let cmd = RECTANGULAR_PATTERN;
    let (features, bodies) = pattern_sources(s, p, cmd)?;
    let dir1 = p.get("dir1").and_then(direction3).ok_or_else(|| bad(cmd, "`dir1` must be [x, y, z]"))?;
    let reference1 = pattern_end(s, p, cmd, "1")?;
    let reference2 = pattern_end(s, p, cmd, "2")?;
    let dir2 = p.get("dir2").and_then(direction3);
    if reference2.is_some() && dir2.is_none() {
        return Err(bad(cmd, "`reference2` requires `dir2` and `count2`"));
    }
    if (reference1.is_some() || reference2.is_some()) && features.is_empty() && bodies.bodies.is_empty() {
        return Err(bad(cmd, "To Object is available for features and bodies"));
    }
    let row1 = pattern_direction(s, p, cmd, "1", true, reference1.is_some())?;
    let row2 = pattern_direction(s, p, cmd, "2", dir2.is_some(), reference2.is_some())?;
    let (alignment, alignment2) = (super::alignment_param(p, "alignment", cmd)?, super::alignment_param(p, "alignment2", cmd)?);
    let skip = pattern_placement_exclusions(p, cmd)?;
    let skip_members = pattern_member_exclusions(s, p, cmd)?;
    if (!skip.is_empty() || !skip_members.is_empty()) && features.is_empty() && bodies.bodies.is_empty() {
        return Err(bad(cmd, "skipping instances is available for features and bodies"));
    }
    let pattern = solidcraft_doc::PatternKind::Rectangular {
        dir1: Dir(dir1),
        // Direction 1 always has a count and a spacing: one worked out is kept as a number.
        count1: row1.count.unwrap_or_else(|| "1".into()),
        spacing1: row1.spacing.unwrap_or_else(|| "0".into()),
        dir2: dir2.map(Dir),
        count2: row2.count,
        spacing2: row2.spacing,
        reference1,
        reference2,
        alignment,
        alignment2,
        reversed: super::reversed_param(p, "reversed", cmd)?,
        reversed2: super::reversed_param(p, "reversed2", cmd)?,
        distance1: row1.distance,
        distance2: row2.distance,
        extent1: row1.extent,
        extent2: row2.extent,
        copy_at_end1: row1.copy_at_end,
        copy_at_end2: row2.copy_at_end,
        skip,
        skip_members,
        spacing_list1: row1.spacing_list,
        spacing_list2: row2.spacing_list,
    };
    Ok((features, pattern, bodies))
}

/// A saved path keeps its original start rule and keeps its frame rule while orientation is unchanged.
fn keep_path_pattern_placement(previous: &FeatureKind, pattern: &mut solidcraft_doc::PatternKind) {
    use solidcraft_doc::PatternKind;
    if let (
        FeatureKind::Pattern { pattern: PatternKind::Path { from_seed: saved_seed, follow_frame: saved_frame, orient: saved_orient, .. }, .. },
        PatternKind::Path { from_seed, follow_frame, orient, .. },
    ) = (previous, pattern)
    {
        *from_seed = *saved_seed;
        if orient == saved_orient {
            *follow_frame = *saved_frame;
        }
    }
}

impl Session {
    /// Copy centers for the rectangular, circular and path pattern forms, in world coordinates.
    /// Include skipped copies so a second click can restore them. The original has no marker.
    pub fn pattern_markers(&self, command: &str, p: &Value) -> Result<Vec<solidcraft_doc::PatternMarker>> {
        self.pattern_marker_info(command, p).map(|info| info.markers)
    }

    /// Marker positions and the number of source members without a safe individual identity.
    pub fn pattern_marker_info(&self, command: &str, p: &Value) -> Result<solidcraft_doc::PatternMarkerInfo> {
        self.pattern_marker_info_for_edit(command, p, None)
    }

    /// Marker positions for an edited pattern, using the saved path placement rules.
    pub fn pattern_marker_info_for_edit(&self, command: &str, p: &Value, editing: Option<u64>) -> Result<solidcraft_doc::PatternMarkerInfo> {
        let form = self.pattern_form(command, p, editing)?;
        let PatternForm { features, pattern, bodies, placements, frame, state, copier } = &form;
        if features.is_empty() && bodies.is_empty() {
            return Ok(solidcraft_doc::PatternMarkerInfo::default());
        }
        let mut info =
            solidcraft_doc::pattern_marker_info_within(&self.doc, state, self.active_component, pattern, features, bodies, placements, *copier)?;
        for marker in &mut info.markers {
            marker.positions = marker.positions.map(|point| solidcraft_doc::apply_point(frame, point));
        }
        Ok(info)
    }

    /// What a drag handle on a circular pattern's total angle, or on a Pattern on Path's spacing or
    /// distance, moves on, in world coordinates: the axis or the path as the pattern in `p` builds
    /// on it, a new one or an edit of `editing`. `None` where that value places no copy by itself
    /// (one instance, even spacing) and for components on a path.
    pub fn pattern_guide_for_edit(&self, command: &str, p: &Value, editing: Option<u64>) -> Result<Option<solidcraft_doc::PatternGuide>> {
        use solidcraft_doc::PatternGuide;
        let form = self.pattern_form(command, p, editing)?;
        let PatternForm { features, pattern, bodies, placements, frame, state, copier } = &form;
        // Copies turn about an axis alike, whatever they are of. Along a path they start where the
        // original sits, which only features and bodies tell.
        if command == PATH_PATTERN && features.is_empty() && bodies.is_empty() {
            return Ok(None);
        }
        let guide = solidcraft_doc::pattern_guide_within(&self.doc, state, self.active_component, pattern, features, bodies, placements, *copier)?;
        Ok(guide.map(|guide| match guide {
            PatternGuide::Turn(mut turn) => {
                turn.origin = solidcraft_doc::apply_point(frame, turn.origin);
                turn.axis = solidcraft_doc::apply_vector(frame, turn.axis);
                PatternGuide::Turn(turn)
            }
            PatternGuide::Run(mut run) => {
                for (_, point) in &mut run.points {
                    *point = solidcraft_doc::apply_point(frame, *point);
                }
                PatternGuide::Run(run)
            }
        }))
    }

    /// The pattern that `command` makes from `p`, or that it makes of `editing`, as its feature
    /// holds it. One of components or of faces has no features or bodies.
    fn pattern_form(&self, command: &str, p: &Value, editing: Option<u64>) -> Result<PatternForm> {
        // The preview of an edit takes a listed body that is left out for now as the edit itself
        // does (#37850), and keeps saved placements as the edit does: a copy to skip is named with
        // the placement it stands at.
        if editing.is_some() && self.redefining.is_none() {
            let placed = matches!(
                editing.and_then(|id| self.doc.feature(id)).map(|feature| &feature.kind),
                Some(FeatureKind::Pattern { placements, .. }) if !placements.is_empty()
            );
            let mut trial = self.scratch();
            trial.redefining = editing;
            if placed || !listed_and_left_out(&trial, &trial.model.state()).is_empty() {
                return trial.pattern_form(command, p, editing);
            }
        }
        let (features, mut pattern, ResolvedBodies { bodies, placements, .. }) = match command {
            RECTANGULAR_PATTERN => rectangular_pattern_input(self, p)?,
            CIRCULAR_PATTERN => circular_pattern_input(self, p)?,
            PATH_PATTERN => path_pattern_input(self, p)?,
            _ => return Err(bad(command, "this command has no selectable pattern copies")),
        };
        if let Some(feature) = editing.and_then(|id| self.doc.feature(id)) {
            keep_path_pattern_placement(&feature.kind, &mut pattern);
        }
        let mut kind = FeatureKind::Pattern {
            faces: Vec::new(),
            faces_body: None,
            features,
            pattern,
            bodies: bodies.into_iter().map(BodyName).collect(),
            placements,
            components: Vec::new(),
            occurrences: Vec::new(),
            seeds: Vec::new(),
            join: false,
            blend_copies_together: false,
            body_name_template: None,
            body_name_start: None,
        };
        let frame = self.active_component_frame();
        if !solidcraft_doc::is_identity(&frame) {
            let inv = solidcraft_doc::mat_inverse(&frame).ok_or_else(|| bad(command, "the component placement has no inverse"))?;
            kind.transform_geometry(&inv);
        }
        if self.doc.units.trim() != "mm" {
            for (_, expr, unit) in kind.inputs_mut() {
                *expr = self.doc.with_design_unit(expr, unit).into();
            }
        }
        let FeatureKind::Pattern { features, pattern, bodies, placements, .. } = kind else {
            return Err(bad(command, "the selection is not a pattern"));
        };
        // An edited Pattern's feature copies are planned on the model as it is just before it, with
        // only the Moves before it, as its replay places them; the end of the timeline holds what
        // comes after it (a body moved into a component). Copied bodies stay on the model the
        // bodies and their placements were resolved in, the current one (#32379 review): a body
        // moved into a component later is found there by its placement, and not before.
        let copier = editing.filter(|_| bodies.is_empty()).and_then(|id| self.doc.feature_index(id));
        let state = match editing {
            Some(id) if copier.is_some() => self.model.state_before(id),
            _ => self.model.state(),
        };
        Ok(PatternForm { features, pattern, bodies, placements, frame, state, copier })
    }
}

/// A pattern as its window gives it, ready to be placed ([`Session::pattern_form`]).
struct PatternForm {
    features: Vec<solidcraft_doc::FeatureId>,
    pattern: solidcraft_doc::PatternKind,
    bodies: Vec<BodyName>,
    placements: Vec<Vec<u64>>,
    /// The active component's place in the world, whose frame the rest is in.
    frame: solidcraft_doc::Mat,
    /// The model its sources are read in.
    state: std::sync::Arc<solidcraft_doc::ModelState>,
    /// Its place in the timeline, for an edited pattern of features.
    copier: Option<usize>,
}

/// One direction of a rectangular pattern as the command gives it (#8523).
struct PatternDirection {
    distance: solidcraft_doc::PatternDistance,
    count: Option<Expr>,
    spacing: Option<Expr>,
    extent: Option<Expr>,
    copy_at_end: bool,
    spacing_list: Vec<Expr>,
}

/// The most spacings a pattern's spacing list holds.
const MAX_SPACING_LIST: usize = 10_000;

/// `spacing_list<k>`: the gaps of a count and spacing list direction, each a number or a length
/// expression, each checked with `check`. Left out or `null`, none.
fn spacing_list(p: &Value, cmd: &str, key: &str, check: &dyn Fn(&str, &str) -> Result<()>) -> Result<Vec<Expr>> {
    let malformed = || bad(cmd, format!("`{key}` must be a list of spacings, each a number or an expression"));
    let items = match p.get(key) {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(items)) if items.len() <= MAX_SPACING_LIST => items,
        Some(Value::Array(_)) => return Err(bad(cmd, format!("`{key}` may list at most {MAX_SPACING_LIST} spacings"))),
        Some(_) => return Err(malformed()),
    };
    let mut out = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let e = match item {
            Value::Number(n) => crate::params::number_text(n).map(Expr::new),
            Value::String(t) if !t.trim().is_empty() && t.len() <= 4096 => Some(Expr::new(t.trim())),
            _ => None,
        }
        .ok_or_else(malformed)?;
        check(&e, &format!("{key} spacing {}", i + 1))?;
        out.push(e);
    }
    Ok(out)
}

/// Direction `k`'s `distance<k>`, `count<k>`, `spacing<k>`, `extent<k>`, `copy_at_end<k>` and
/// `spacing_list<k>`.
/// When `used` (direction 1, or a direction 2 with its `dir2`), the values its distance type
/// needs are required and the row is worked out now, so a count over the limit or a spacing
/// longer than the extent is refused with its own message; a count or spacing worked out and
/// not given is kept as the number it came to, so switching the distance type back finds it.
fn pattern_direction(s: &Session, p: &Value, cmd: &str, k: &str, used: bool, reference: bool) -> Result<PatternDirection> {
    use solidcraft_doc::PatternDistance;
    let key = |what: &str| format!("{what}{k}");
    if reference {
        let count = req_expr(cmd, p, &key("count"))?;
        check_count(s, &count, cmd, &key("count"))?;
        return Ok(PatternDirection {
            distance: PatternDistance::default(),
            count: Some(count),
            spacing: None,
            extent: None,
            copy_at_end: false,
            spacing_list: Vec::new(),
        });
    }
    // Read again where the pattern is built; a malformed one is refused there.
    let alignment = super::alignment_param(p, if k == "1" { "alignment" } else { "alignment2" }, cmd).unwrap_or_default();
    let distance = match p.get(key("distance").as_str()) {
        None | Some(Value::Null) => PatternDistance::default(),
        Some(v) => v.as_str().and_then(PatternDistance::from_word).ok_or_else(|| {
            bad(cmd, format!("`{}` must be count_spacing, count_extent, spacing_extent, count_list or count_total", key("distance")))
        })?,
    };
    let copy_at_end = match p.get(key("copy_at_end").as_str()) {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, format!("`{}` must be true or false", key("copy_at_end"))))?,
    };
    // A second direction set by count and spacing is left out without either, as it always was.
    let used = used
        && !(k == "2" && distance == PatternDistance::CountTotal && (expr(p, &key("count")).is_none() || expr(p, &key("extent")).is_none()))
        && (k == "1" || !distance.is_default() || (expr(p, &key("count")).is_some() && expr(p, &key("spacing")).is_some()));
    let given = |what: &str, needed: bool| -> Result<Option<Expr>> {
        let name = key(what);
        if used && needed { req_expr(cmd, p, &name).map(Some) } else { Ok(expr(p, &name)) }
    };
    let count = given("count", distance.uses_count())?;
    let spacing = given("spacing", distance.uses_spacing())?;
    let extent = given("extent", distance.uses_extent())?;
    // Checked as the feature evaluates them, a bare number in an expression in the design's
    // unit, so a length the row accepts below isn't refused here first.
    let vals = s.doc.evaluation_values();
    let check_length = |e: &str, what: &str| -> Result<()> {
        typed(e)
            .and_then(|()| solidcraft_doc::Document::eval_as_features(&vals, e, Kind::Length))
            .map(|_| ())
            .map_err(|err| bad(cmd, format!("{what}: {err}")))
    };
    let list = spacing_list(p, cmd, &key("spacing_list"), &check_length)?;
    if used && distance.uses_list() && list.is_empty() {
        return Err(bad(cmd, format!("`{}` must list at least one spacing", key("spacing_list"))));
    }
    if let Some(c) = &count {
        check_count(s, c, cmd, &key("count"))?;
    }
    for (name, e) in [(key("spacing"), &spacing), (key("extent"), &extent)] {
        if let Some(e) = e {
            check_length(e, &name)?;
        }
    }
    // The extent forms refuse a zero spacing where the pattern is built; a count and a spacing
    // are refused here.
    if used
        && distance.is_default()
        && let (Some(c), Some(sp)) = (&count, &spacing)
    {
        refuse_zero_spacing(s, cmd, c, sp, &key("spacing"))?;
    }
    let mut direction = PatternDirection {
        distance,
        count,
        spacing,
        extent,
        copy_at_end: copy_at_end && distance == PatternDistance::SpacingExtent,
        // Kept only where it's used: switching the type away and back in the dialog finds it there.
        spacing_list: if distance.uses_list() { list } else { Vec::new() },
    };
    if !used {
        return Ok(direction);
    }
    let given = solidcraft_doc::PatternRowValues {
        // The evaluator subtracts the measured seed width from the positive total.
        distance: if distance == PatternDistance::CountTotal { PatternDistance::CountExtent } else { distance },
        count: direction.count.as_deref(),
        spacing: direction.spacing.as_deref(),
        extent: direction.extent.as_deref(),
        spacing_list: &direction.spacing_list,
        copy_at_end: direction.copy_at_end,
    };
    let show = |v| super::sketch_modify::length_shown(&s.doc, v, || format!("{v} mm"));
    let row = solidcraft_doc::pattern_row_shown(&vals, given, alignment, &show).map_err(|e| bad(cmd, format!("direction {k}: {e}")))?;
    if direction.count.is_none() {
        direction.count = Some(row.count.to_string().into());
    }
    if direction.spacing.is_none() {
        direction.spacing = Some(format!("{} mm", row.step).into());
    }
    Ok(direction)
}

/// Name the target in the displayed model before it is stored in the authoring frame.
fn pattern_end(s: &Session, p: &Value, cmd: &str, k: &str) -> Result<Option<Box<solidcraft_doc::PatternEnd>>> {
    use super::construct::GeoForm;
    let reference = format!("reference{k}");
    let offset = format!("offset{k}");
    let Some(value) = p.get(&reference) else {
        if p.get(&offset).is_some() {
            return Err(bad(cmd, format!("`{offset}` requires `{reference}`")));
        }
        return Ok(None);
    };
    if ["spacing", "extent", "distance"].into_iter().any(|key| p.get(format!("{key}{k}")).is_some_and(|v| !v.is_null())) {
        return Err(bad(cmd, format!("`{reference}` supplies direction {k}'s extent and spacing")));
    }
    let mut target = match super::construct::geo_form(value) {
        Ok(GeoForm::Face(at)) => GeoRef::Face { at, name: None, body: None },
        Ok(GeoForm::Edge(at)) => GeoRef::Edge { at, name: None },
        Ok(GeoForm::Saved(target)) => target,
        _ => super::construct::geo(s, Some(value), cmd, &reference)?,
    };
    match &target {
        GeoRef::Edge { .. } | GeoRef::Face { .. } | GeoRef::Plane { .. } => {}
        GeoRef::Datum { datum } if matches!(datum.item, DatumItem::XY | DatumItem::XZ | DatumItem::YZ) => {}
        _ => return Err(bad(cmd, format!("`{reference}` must pick a straight edge, planar face or plane"))),
    }
    if matches!(target, GeoRef::Face { name: None, .. } | GeoRef::Edge { name: None, .. }) {
        target.name_picks(&*s.world_state()?);
    }
    let distance = if p.get(&offset).is_some() { req_expr(cmd, p, &offset)? } else { "0 mm".into() };
    let amount = built_length(s, &distance).map_err(|err| bad(cmd, format!("{offset}: {err}")))?;
    if !amount.is_finite() || amount < 0.0 {
        return Err(bad(cmd, format!("`{offset}` must be a finite distance of zero or more")));
    }
    Ok(Some(Box::new(solidcraft_doc::PatternEnd { target, offset: distance })))
}

/// The line a circular pattern or a plane at an angle turns about, as [`axis_line`] reads it,
/// except that the origin of `{origin, dir}` may be length expressions, kept so the feature
/// follows them (#10852).
pub(super) fn axis_line_exprs(
    s: &Session,
    p: &Value,
    cmd: &str,
) -> Result<(PointExpr, Vec3, Option<solidcraft_doc::construct::GeoRef>, Option<solidcraft_doc::FeatureId>)> {
    if let Some(a @ Value::Object(o)) = p.get("axis")
        && o.contains_key("origin")
        && !super::is_model_axis(a)
        && !super::construct::is_sketch_curve_ref(a)
    {
        // Read under its full name, so a refusal says which origin it means.
        let origin = point_param(s, &json!({ "axis.origin": o.get("origin") }), "axis.origin", cmd)?;
        let dir = a.get("dir").and_then(direction3).and_then(|d| d.normalized()).ok_or_else(|| bad(cmd, "axis needs a non-zero `dir`"))?;
        return Ok((origin.unwrap_or_else(|| solidcraft_doc::point_expr(Vec3::ZERO)), dir, None, None));
    }
    let (origin, dir, axis_ref, axis_feature) = axis_line(s, p, cmd)?;
    Ok((solidcraft_doc::point_expr(origin), dir, axis_ref, axis_feature))
}

fn pattern_circ(s: &mut Session, p: &Value) -> Result<Value> {
    let (features, pattern, bodies) = circular_pattern_input(s, p)?;
    // Direct commands and edits both supply a world axis, and the pattern owns its mapping.
    let _world = crate::frames::world_geometry();
    let mut reply = finish_pattern(s, p, features, pattern, bodies)?;
    append_circular_pattern_advice(s, p, &mut reply);
    Ok(reply)
}

/// Some copies of a circular pattern over more than a full turn can land on others (4 instances
/// over 720 deg: the last is back on the original), which nothing in the model shows (#9088). It
/// is said, not refused: past a full turn the copies can all stand apart (8 over 400 deg). With
/// copies left out, those may be the ones that would land on others, so nothing is said. Both
/// creation and redefinition report it.
pub(super) fn append_circular_pattern_advice(s: &Session, p: &Value, reply: &mut Value) {
    let leaves_out = |key: &str| p.get(key).and_then(Value::as_array).is_some_and(|list| !list.is_empty());
    if leaves_out("skip") || leaves_out("skip_members") {
        return;
    }
    let Some(count) = expr(p, "count") else { return };
    let angle = expr(p, "angle").unwrap_or_else(|| "360 deg".into());
    if let Some((instances, places)) = solidcraft_doc::circular_pattern_places(&s.doc.evaluation_values(), &count, &angle)
        && places < instances
    {
        let note = format!(
            "{} of {} copies land on the original or on another copy: `angle` goes past a full turn (360 deg spaces them evenly round the axis)",
            instances - places,
            instances - 1
        );
        append_reply_warning(reply, &note);
    }
}

fn circular_pattern_input(s: &Session, p: &Value) -> Result<PatternInput> {
    let cmd = CIRCULAR_PATTERN;
    let (features, bodies) = pattern_sources(s, p, cmd)?;
    let (origin, axis, axis_ref, axis_feature) = axis_line_exprs(s, p, cmd)?;
    let count = req_expr(cmd, p, "count")?;
    check_count(s, &count, cmd, "count")?;
    let angle = optional_expr(p, "angle", cmd)?.unwrap_or_else(|| "360 deg".into());
    check_expr(s, &angle, Kind::Angle, cmd, "angle")?;
    refuse_stacking_angle(s, cmd, &count, &angle)?;
    let skip = pattern_placement_exclusions(p, cmd)?;
    let skip_members = pattern_member_exclusions(s, p, cmd)?;
    if (!skip.is_empty() || !skip_members.is_empty()) && features.is_empty() && bodies.bodies.is_empty() {
        return Err(bad(cmd, "skipping instances is available for features and bodies"));
    }
    let pattern = solidcraft_doc::PatternKind::Circular {
        origin,
        axis: Dir(axis),
        count,
        angle,
        alignment: super::alignment_param(p, "alignment", cmd)?,
        reversed: super::reversed_param(p, "reversed", cmd)?,
        axis_ref,
        axis_feature,
        skip,
        skip_members,
    };
    Ok((features, pattern, bodies))
}

fn pattern_path(s: &mut Session, p: &Value) -> Result<Value> {
    let (features, pattern, bodies) = path_pattern_input(s, p)?;
    finish_pattern(s, p, features, pattern, bodies)
}

fn path_pattern_input(s: &Session, p: &Value) -> Result<PatternInput> {
    let cmd = PATH_PATTERN;
    let (features, bodies) = pattern_sources(s, p, cmd)?;
    // The path is a chain of a body's edges (#16084) or the curves of a sketch.
    let (path_sketch, path, path_body, path_edges) = if p.get("path_body").is_some_and(|b| !b.is_null()) {
        one_sketch_path(s, p, cmd)?
    } else {
        let path_sketch = sketch_id(s, p.get("path_sketch").or_else(|| p.get("sketch")), cmd, "path_sketch")?;
        let path = string_list(cmd, p, "path")?;
        if path.is_empty() || path.len() > 1000 {
            return Err(bad(cmd, "`path` must list 1…1000 curve ids"));
        }
        (path_sketch, path, None, Vec::new())
    };
    let count = req_expr(cmd, p, "count")?;
    check_count(s, &count, cmd, "count")?;
    let even_spacing = match p.get("even_spacing") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`even_spacing` must be true or false")),
    };
    let (spacing, extent) = match (optional_expr(p, "spacing", cmd)?, optional_expr(p, "distance", cmd)?) {
        (None, None) if even_spacing => ("0".into(), false),
        _ if even_spacing => return Err(bad(cmd, "even_spacing replaces spacing and distance")),
        (Some(x), _) => (x, false),
        (None, Some(x)) => (x, true),
        (None, None) => return Err(bad(cmd, "give `spacing` (between instances) or `distance` (first to last)")),
    };
    // Even spacing computes the step from the path. Its stored zero is a placeholder.
    if !even_spacing {
        check_expr(s, &spacing, Kind::Length, cmd, "spacing")?;
        refuse_zero_spacing(s, cmd, &count, &spacing, if extent { "distance" } else { "spacing" })?;
    }
    let orient = match str_(p, "orientation") {
        None | Some("identical") => false,
        Some("path" | "path_direction" | "along_path") => true,
        Some(o) => return Err(bad(cmd, format!("unknown orientation `{o}` (identical or path)"))),
    };
    let straight_spacing = match str_(p, "spacing_measured") {
        None | Some("along_path") => false,
        Some("straight") => true,
        Some(m) => return Err(bad(cmd, format!("unknown spacing_measured `{m}` (along_path or straight)"))),
    };
    let flip = bool_(p, "flip").unwrap_or(false);
    // The start point: a distance along the path, or a fraction of its length. A value given
    // that isn't a number or an expression is refused rather than read as the path's start.
    for key in ["start", "start_fraction"] {
        if p.get(key).is_some_and(|v| !v.is_null()) && expr(p, key).is_none() {
            return Err(bad(cmd, format!("`{key}` {}", expr_problem(p.get(key)))));
        }
    }
    let (start, start_fraction) = match (expr(p, "start"), expr(p, "start_fraction")) {
        (Some(_), Some(_)) => return Err(bad(cmd, "give `start` (a distance along the path) or `start_fraction` (0…1 of its length), not both")),
        (Some(x), None) => {
            check_expr(s, &x, Kind::Length, cmd, "start")?;
            (Some(x), None)
        }
        (None, Some(x)) => {
            check_expr(s, &x, Kind::Unitless, cmd, "start_fraction")?;
            (None, Some(x))
        }
        (None, None) => (None, None),
    };
    let skip = pattern_placement_exclusions(p, cmd)?;
    let skip_members = pattern_member_exclusions(s, p, cmd)?;
    if (!skip.is_empty() || !skip_members.is_empty()) && features.is_empty() && bodies.bodies.is_empty() {
        return Err(bad(cmd, "skipping instances is available for features and bodies"));
    }
    let pattern = solidcraft_doc::PatternKind::Path {
        path_sketch: SketchId(path_sketch),
        path,
        path_body,
        path_edges,
        count,
        spacing,
        extent,
        flip,
        orient,
        start,
        start_fraction,
        follow_frame: true,
        even_spacing,
        from_seed: true,
        skip,
        skip_members,
        straight_spacing,
    };
    Ok((features, pattern, bodies))
}

/// Read the same plane in Mirror execution and its read-only body-contact preview.
pub(crate) fn mirror_plane(s: &Session, p: &Value, cmd: &str) -> Result<solidcraft_doc::PlaneRef> {
    match p.get("plane").filter(|value| value.get("face").is_some()) {
        Some(face) => super::sketch::face::capture(s, face, cmd),
        None => plane_param(s, p.get("plane"), cmd),
    }
}

fn mirror(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.mirror";
    let given = |key: &&str| p.get(*key).is_some_and(|v| !v.is_null());
    if !string_list(cmd, p, "components")?.is_empty() {
        let other = ["features", "bodies", "placements", "combine", "touching", "name", "body_name", "body_names", "participants"];
        if let Some(key) = other.into_iter().find(given) {
            return Err(bad(cmd, format!("`{key}` does not go with `components`")));
        }
        // Placed again as the mirror image; the plane is in the active component's frame.
        return super::component::mirror::mirror(s, p, cmd, s.active_component);
    }
    if let Some(key) = ["as", "symmetry", "follow"].into_iter().find(given) {
        return Err(bad(cmd, format!("`{key}` needs `components`")));
    }
    let bodies = string_list(cmd, p, "bodies")?;
    let explicit_placements = body_placements(p, cmd)?;
    if !explicit_placements.is_empty() && bodies.is_empty() {
        return Err(bad(cmd, "`placements` requires `bodies`"));
    }
    let features = if bodies.is_empty() { source_features(s, p, cmd)? } else { Vec::new() };
    let picked_face = p.get("plane").filter(|value| value.get("face").is_some());
    let plane = mirror_plane(s, p, cmd)?;
    let combine = bool_(p, "combine").unwrap_or(false);
    let ResolvedBodies { bodies, placements, warning } = if explicit_placements.is_empty() {
        // A joined copy changes its own body, which every placement shows already.
        placed_bodies(s, bodies, cmd, if combine { KeepPlacement::Always } else { KeepPlacement::Elsewhere })?
    } else {
        resolve_explicit_placements(s, bodies, explicit_placements, cmd)?
    };
    if picked_face.is_some() {
        super::sketch::face::capture_positions(s, &plane)?;
    }
    let sources = features.clone();
    let kind = FeatureKind::Mirror { features, plane, bodies: bodies.iter().cloned().map(BodyName).collect(), combine, placements };
    let mut reply = add_copy_of_features(s, p, kind, &sources, cmd, picked_face.is_some())?;
    if !combine {
        super::print_face::copies_keep_print_faces(s, &reply, &bodies);
    }
    if bodies.is_empty() {
        copy_keeps_appearance(s, &reply, &[], cmd)?;
    } else if !combine || bodies.len() == 1 {
        copies_keep_looks(s, &reply, &bodies)?;
    }
    if let Some(note) = warning {
        append_reply_warning(&mut reply, &note);
    }
    Ok(reply)
}

/// The point a face appearance given to a copy is saved at: the point of face `index` nearest the
/// origin, moved clear of the face's edges. The nearest point itself is often a corner, which a
/// pick takes for the faces beside it as well, so clearing one of them took this one's colour.
/// `None` for a face with no exact geometry.
fn face_look_point(body: &solidcraft_kernel::Body, index: usize) -> Result<Option<Vec3>> {
    let near = solidcraft_kernel::guard("face appearance", || {
        solidcraft_kernel::point_closest(Vec3::ZERO, body, solidcraft_kernel::Members::Faces(&[index]))
    })?;
    let Some(near) = near else { return Ok(None) };
    // As far from the edges as a face found again is picked (`FaceHit::pick_point`).
    let reach = 4.0 * (body.size() * 1e-3).max(1e-3);
    Ok(Some(body.face_point_clear_of_edges(index, near.to, reach).ok().flatten().unwrap_or(near.to)))
}

/// Copies are made of what the bodies they were made from are: each takes its source's body and
/// face appearances, unless it has its own (kept under its name from before), and what `body.mass`
/// and `body.collision` say of its source, as a pattern's copies do. Physical material is
/// inherited dynamically via [`solidcraft_doc::Document::resolved_body_material`]. The copies are
/// the bodies feature `reply` made, in the order of `sources`, as
/// [`super::print_face::copies_keep_print_faces`] takes them.
pub(super) fn copies_keep_looks(s: &mut Session, reply: &Value, sources: &[String]) -> Result<()> {
    let Some(id) = reply.get("feature").and_then(Value::as_u64) else { return Ok(()) };
    let state = s.model.state();
    let copies: Vec<_> = state.bodies.iter().filter(|b| b.feature == id).collect();
    if copies.len() != sources.len() {
        return Ok(());
    }
    let mut pairs = Vec::new();
    let mut faces = Vec::new();
    for (source, copy) in sources.iter().zip(copies) {
        let Some(source) = state.body(source) else { continue };
        pairs.push((copy.definition_name().to_string(), source.definition_name().to_string()));
        let looks = s.doc.authored_face_colors(source);
        if looks.is_empty() {
            continue;
        }
        let source_names = solidcraft_doc::naming::face_names(source);
        let painted_at: std::collections::BTreeMap<usize, Vec3> = s.doc.face_look_pieces(source).into_iter().flatten().collect();
        let copy_names = solidcraft_doc::naming::face_names(copy);
        let mut indices = std::collections::BTreeMap::<&str, Option<usize>>::new();
        for (index, name) in copy_names.iter().enumerate() {
            if solidcraft_doc::naming::face_name_exact(copy, index) {
                indices.entry(name.as_str()).and_modify(|found| *found = None).or_insert(Some(index));
            }
        }
        let assigned: std::collections::BTreeSet<_> = s.doc.authored_face_colors(copy).into_iter().map(|(index, _)| index).collect();
        for (source_index, look) in looks {
            if !solidcraft_doc::naming::face_name_exact(source, source_index) {
                continue;
            }
            let Some(source_name) = source_names.get(source_index) else { continue };
            // Mirror's exact history appends one instance to each source face, including
            // the complete identity of a split face or a face from an earlier copy.
            let name = format!("{source_name}@F{id}.1");
            let Some(index) = indices.get(name.as_str()).copied().flatten().filter(|index| !assigned.contains(index)) else { continue };
            // On a side made from several sketch lines, the line the paint was put on.
            let name = match painted_at.get(&source_index).and_then(|p| source.picked_face_name(source_index, *p)) {
                Some(picked) => format!("{picked}@F{id}.1"),
                None => name,
            };
            if s.doc.appearances.faces.len().saturating_add(faces.len()) >= 100_000 {
                return Err(bad("solid.mirror", "too many face appearances"));
            }
            // The name chooses the face; the exact trimmed face supplies its saved point.
            let point =
                face_look_point(&copy.body, index)?.ok_or_else(|| bad("solid.mirror", "the copied face has no exact geometry for its appearance"))?;
            faces.push(solidcraft_doc::appearance::FaceLook {
                body: copy.definition_name().to_string(),
                point,
                look,
                name: Some(name),
                strict_name: false,
                certificate: None,
            });
        }
    }
    for (copy, from) in &pairs {
        take_plastic_rule(s, copy, from);
        let mass = s.doc.mass_choice(from);
        if s.doc.mass_choice(copy) != mass {
            s.doc_mut().set_mass_choice(copy, mass);
        }
        if let Some(shape) = s.doc.collision_shapes.get(from).copied() {
            s.doc_mut().collision_shapes.insert(copy.clone(), shape);
        }
    }
    let needs = |copy: &str, from: &str| {
        (!s.doc.appearances.bodies.contains_key(copy) && s.doc.appearances.bodies.contains_key(from))
            || (s.doc.identification_body(copy).is_none() && s.doc.identification_body(from).is_some())
    };
    if faces.is_empty() && !pairs.iter().any(|(copy, from)| needs(copy, from)) {
        return Ok(());
    }
    let doc = s.doc_mut();
    for (copy, from) in pairs {
        if let Some(tint) = doc.identification_body(&from) {
            doc.identification.bodies.entry(copy.clone()).or_insert(tint);
        }
        if !doc.appearances.bodies.contains_key(&copy)
            && let Some(look) = doc.appearances.bodies.get(&from).cloned()
        {
            doc.appearances.bodies.insert(copy, look);
        }
    }
    doc.appearances.faces.extend(faces);
    Ok(())
}

/// How the picked bodies meet the mirror plane. A plane through a body can put the
/// reflected material inside the original. A plane at its boundary cannot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MirrorContact {
    Apart,
    Touching,
    Crossing,
}

impl Session {
    /// Whether mirroring bodies (`solid.mirror`'s parameters, `bodies` and `plane`) leaves a
    /// copy overlapping or touching the body it was made from: the Mirror dialog then joins it
    /// (Join), and otherwise makes it a body of its own (New Body).
    ///
    /// A copy meets its body exactly when the body reaches the mirror plane: what lies on the
    /// plane stays where it is, in both; a body wholly to one side has its copy wholly to the
    /// other. So no boolean is needed, only how far the body reaches along the plane's normal,
    /// from its exact box (SMLib's tight one, never a mesh), the body turned first so the normal
    /// is an axis unless it is one already. `None` when there is no body to mirror or it cannot be
    /// checked (a feature mirrored, a missing body, a mesh body).
    pub fn mirror_meets(&self, p: &Value) -> Result<Option<bool>> {
        Ok(self.mirror_contact(p)?.map(|contact| contact != MirrorContact::Apart))
    }

    /// Distinguish a touching copy from one that can fill a cut in its source.
    /// With several picks, a crossing takes precedence over a touch.
    pub fn mirror_contact(&self, p: &Value) -> Result<Option<MirrorContact>> {
        let cmd = "solid.mirror";
        let sources = string_list(cmd, p, "bodies")?;
        if sources.is_empty() {
            return Ok(None);
        }
        let explicit_placements = body_placements(p, cmd)?;
        let resolved = if explicit_placements.is_empty() {
            placed_bodies(self, sources, cmd, KeepPlacement::Always)?
        } else {
            resolve_explicit_placements(self, sources, explicit_placements, cmd)?
        };
        let mapped = if crate::frames::placed(self) { crate::frames::to_local(self, cmd, p)? } else { None };
        let local_p = mapped.as_ref().unwrap_or(p);
        let plane = mirror_plane(self, local_p, cmd)?;
        let state = self.model.state();
        // As the Mirror builds its plane: `1 - w` in an inch design is in inches (#9015).
        let vals = self.doc.evaluation_values();
        let placed_doc = self.placed_document();
        let pl_world = match &plane {
            solidcraft_doc::PlaneRef::Construction { feature, placement: None } => {
                if let Some(f) = self.doc.feature(feature.0)
                    && let Some(solidcraft_doc::construct::ConstructGeom::Plane(pl)) =
                        state.construct.iter().find(|c| c.feature == f.id).map(|c| &c.geom)
                {
                    let src = if f.component == self.active_component {
                        self.active_component_frame()
                    } else {
                        placed_doc.component_transform(f.component)
                    };
                    let Some(world) = solidcraft_doc::map_plane(&src, pl) else { return Ok(None) };
                    world
                } else {
                    let pl = self.doc.resolve_plane_in(&vals, &plane, 0, self.active_component, Some(&state))?;
                    let Some(world) = solidcraft_doc::map_plane(&self.active_component_frame(), &pl) else { return Ok(None) };
                    world
                }
            }
            _ => {
                let pl = self.doc.resolve_plane_in(&vals, &plane, 0, self.active_component, Some(&state))?;
                let Some(world) = solidcraft_doc::map_plane(&self.active_component_frame(), &pl) else { return Ok(None) };
                world
            }
        };
        // Once one copy touches, a later body we cannot check must not undo Join.
        let mut contact = None;
        for (k, name) in resolved.bodies.iter().enumerate() {
            let (b, mut body_world) = match resolved.placements.get(k) {
                Some(path) => {
                    let Some((comp, m)) = placed_doc.path_placement(path) else { return Ok(contact) };
                    let Some(b) =
                        state.bodies.iter().find(|b| b.name == *name && self.doc.model_body_component(b) == comp).or_else(|| state.body(name))
                    else {
                        return Ok(contact);
                    };
                    (b, m)
                }
                None => {
                    let Some(b) = state.body(name) else { return Ok(contact) };
                    let m = placed_doc.component_transform(self.doc.model_body_component(b));
                    (b, m)
                }
            };
            if b.body.is_mesh() {
                return Ok(contact);
            }
            if let Some(offset) = self.doc.model_body_offset(b) {
                body_world = solidcraft_doc::mat_mul(&body_world, offset);
            }
            let pl = if solidcraft_doc::is_identity(&body_world) {
                pl_world
            } else {
                let Some(inv) = solidcraft_doc::mat_inverse(&body_world) else { return Ok(contact) };
                let Some(local) = solidcraft_doc::map_plane(&inv, &pl_world) else { return Ok(contact) };
                local
            };
            let Some(n) = pl.normal().normalized() else { return Ok(contact) };
            let level = pl.origin.dot(n);
            // Use the box directly only for an axis normal. Even a tiny tilt can
            // contribute to the plane level far from the origin.
            let axis = match (n.x, n.y, n.z) {
                (x, 0.0, 0.0) => Some((0, x)),
                (0.0, y, 0.0) => Some((1, y)),
                (0.0, 0.0, z) => Some((2, z)),
                _ => None,
            };
            let (low, high) = match axis {
                Some((i, sign)) => {
                    let bb = b.body.exact_bounds()?;
                    let (lo, hi) = match i {
                        0 => (bb.min.x, bb.max.x),
                        1 => (bb.min.y, bb.max.y),
                        _ => (bb.min.z, bb.max.z),
                    };
                    if sign > 0.0 { (lo, hi) } else { (-hi, -lo) }
                }
                None => {
                    // Otherwise a turn taking the normal to z, with two directions square to it.
                    let side = if n.x.abs() < 0.9 { Vec3::new(1.0, 0.0, 0.0) } else { Vec3::new(0.0, 1.0, 0.0) };
                    let Some(u) = side.cross(n).normalized() else { return Ok(contact) };
                    let v = n.cross(u);
                    let onto = [[u.x, v.x, n.x, 0.0], [u.y, v.y, n.y, 0.0], [u.z, v.z, n.z, 0.0], [0.0, 0.0, 0.0, 1.0]];
                    let bb = solidcraft_kernel::transform_matrix(&b.body, onto)?.exact_bounds()?;
                    (bb.min.z, bb.max.z)
                }
            };
            let tol = 2.0 * b.body.tolerance();
            if low < level - tol && high > level + tol {
                return Ok(Some(MirrorContact::Crossing));
            }
            if low <= level + tol && high >= level - tol {
                contact = Some(MirrorContact::Touching);
            }
        }
        Ok(Some(contact.unwrap_or(MirrorContact::Apart)))
    }
}

type BodyFrameEntry = (String, String, u64, Vec<u64>, solidcraft_doc::Mat);

/// Attach a command-level warning to a feature reply without overwriting an evaluator warning.
pub(crate) fn append_reply_warning(reply: &mut Value, note: &str) {
    let Some(obj) = reply.as_object_mut() else { return };
    match obj.get("warning").and_then(Value::as_str) {
        Some(existing) if !existing.is_empty() => {
            obj.insert("warning".into(), Value::String(format!("{existing}; {note}")));
        }
        _ => {
            obj.insert("warning".into(), Value::String(note.to_string()));
        }
    }
}

/// Explicit per-body placement paths (`placements`: list of occurrence-id paths from the root,
/// each `[]` for a root body or `[occ_id, ...]`), empty when omitted or `null`.
fn body_placements(p: &Value, cmd: &str) -> Result<Vec<Vec<u64>>> {
    let list = match p.get("placements") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(list) => list,
    };
    let want = || bad(cmd, "`placements` must list occurrence paths, each a list of occurrence ids");
    let paths: Vec<Vec<u64>> = list
        .as_array()
        .ok_or_else(want)?
        .iter()
        .map(|path| path.as_array().and_then(|ids| ids.iter().map(Value::as_u64).collect::<Option<Vec<u64>>>()))
        .collect::<Option<_>>()
        .ok_or_else(want)?;
    if paths.len() > 10_000 {
        return Err(bad(cmd, "`placements` must list at most 10000 occurrence paths"));
    }
    let max_len = solidcraft_doc::MAX_PLACEMENT_DEPTH + 1;
    if paths.iter().any(|path| path.len() > max_len) {
        return Err(bad(cmd, format!("each placement path must list at most {max_len} occurrence ids")));
    }
    Ok(paths)
}

/// Occurrence id -> occurrence name lookup built once per resolution.
fn occurrence_names(doc: &solidcraft_doc::Document) -> std::collections::HashMap<u64, &str> {
    let mut map = std::collections::HashMap::with_capacity(doc.occurrences.len());
    for o in &doc.occurrences {
        map.entry(o.id).or_insert(o.name.as_str());
    }
    map
}

/// Occurrence path label (`Part:1` or `Sub:1/Part:2`) for a non-empty occurrence path.
fn occurrence_path_label(occ_names: &std::collections::HashMap<u64, &str>, path: &[u64]) -> Option<String> {
    if path.is_empty() {
        return None;
    }
    let names: Option<Vec<&str>> = path.iter().map(|id| occ_names.get(id).copied()).collect();
    Some(names?.join("/"))
}

/// Explicitly occurrence-qualified body label (`NAME (Occ:1)` or `NAME (Sub:1/Occ:1)`).
fn qualified_body_name(occ_names: &std::collections::HashMap<u64, &str>, own: &str, path: &[u64]) -> Option<String> {
    Some(format!("{own} ({})", occurrence_path_label(occ_names, path)?))
}

/// Actionable name for a placement of `own`: uses `world` when already qualified, else
/// `NAME (Occ:1)` when that label uniquely identifies this placement among `frames`, else `world`.
fn placement_display_name(
    occ_names: &std::collections::HashMap<u64, &str>,
    frames: &[BodyFrameEntry],
    world: &str,
    own: &str,
    path: &[u64],
) -> String {
    if world != own {
        return world.to_string();
    }
    if let Some(label) = qualified_body_name(occ_names, own, path) {
        let unique = frames.iter().filter(|(_, o, _, p, _)| qualified_body_name(occ_names, o, p).as_deref() == Some(label.as_str())).count() == 1
            && !frames.iter().any(|(w, ..)| w == &label);
        if unique {
            return label;
        }
    }
    world.to_string()
}

/// Actionable list of placement names for `own`, capped so large assemblies stay readable.
fn format_placement_choices(occ_names: &std::collections::HashMap<u64, &str>, frames: &[BodyFrameEntry], own: &str) -> String {
    const LIMIT: usize = 8;
    let matches: Vec<String> = frames
        .iter()
        .filter(|(_, frame_own, ..)| frame_own == own)
        .map(|(world, frame_own, _, path, _)| format!("`{}`", placement_display_name(occ_names, frames, world, frame_own, path)))
        .collect();
    if matches.len() <= LIMIT {
        matches.join(", ")
    } else {
        let head = matches.iter().take(LIMIT).cloned().collect::<Vec<_>>().join(", ");
        format!("{head}, … ({} total)", matches.len())
    }
}

/// Match a body name against placed frames: exact world name first (`Body1`, `Body1 (Occ:2)`,
/// fallback `@occ[...]`), then an unambiguous explicit occurrence-qualified name (`Body1 (Occ:1)`).
fn find_placed_frame<'a>(
    occ_names: &std::collections::HashMap<u64, &str>,
    frames: &'a [BodyFrameEntry],
    name: &str,
    cmd: &str,
) -> Result<Option<(&'a BodyFrameEntry, bool)>> {
    if let Some(entry) = frames.iter().find(|(world, ..)| world == name) {
        let bare = entry.0 == entry.1;
        return Ok(Some((entry, bare)));
    }
    let mut qualified = frames.iter().filter(|(_, own, _, path, _)| qualified_body_name(occ_names, own, path).as_deref() == Some(name));
    let Some(first) = qualified.next() else { return Ok(None) };
    if qualified.next().is_some() {
        let choices = format_placement_choices(occ_names, frames, &first.1);
        let hint = if cmd == "solid.mirror" { " or pass `placements`" } else { "" };
        return Err(bad(cmd, format!("`{name}` matches more than one placement: name one of {choices}{hint}")));
    }
    Ok(Some((first, false)))
}

/// Resolve explicit `(body, placement)` pairs given via `bodies` + `placements`: each path must
/// be an active placement showing its body's component, and duplicate `(body, placement)` pairs
/// are refused.
fn resolve_explicit_placements(s: &Session, names: Vec<String>, placements: Vec<Vec<u64>>, cmd: &str) -> Result<ResolvedBodies> {
    if placements.len() != names.len() {
        return Err(bad(cmd, "`placements` must have one occurrence path per entry in `bodies`"));
    }
    let st = s.model.state();
    let frames = s.doc.body_frames_with_source(&st);
    let occ_names = occurrence_names(&s.doc);
    let mut resolved_bodies = Vec::with_capacity(names.len());
    let mut resolved_paths = Vec::with_capacity(placements.len());
    let mut seen: std::collections::BTreeSet<(String, Vec<u64>)> = std::collections::BTreeSet::new();
    for (name, path) in names.into_iter().zip(placements) {
        let (at, _) = s.doc.path_placement(&path).ok_or_else(|| bad(cmd, format!("no placement {path:?}")))?;
        let own = if let Some(mb) = st.bodies.iter().find(|b| b.name == name && s.doc.model_body_component(b) == at) {
            mb.name.clone()
        } else if let Some((_, own, ..)) = frames.iter().find(|(world, own, component, matched_path, _)| {
            *component == at
                && matched_path == &path
                && (world == &name || qualified_body_name(&occ_names, own, matched_path).as_deref() == Some(name.as_str()))
        }) {
            own.clone()
        } else if st.body(&name).is_some() {
            return Err(bad(cmd, format!("placement {path:?} does not show body `{name}`")));
        } else if let Some(((_, own, component, matched_path, _), _)) = find_placed_frame(&occ_names, &frames, &name, cmd)? {
            if matched_path != &path {
                return Err(bad(cmd, format!("body `{name}` is at placement {matched_path:?}, not {path:?}")));
            }
            if *component != at {
                return Err(bad(cmd, format!("placement {path:?} does not show body `{name}`")));
            }
            own.clone()
        } else {
            return Err(bad(cmd, format!("no body `{name}`")));
        };
        if !seen.insert((own.clone(), path.clone())) {
            return Err(bad(cmd, format!("body `{own}` was listed more than once at placement {path:?}")));
        }
        resolved_bodies.push(own);
        resolved_paths.push(path);
    }
    shown_as_placed(s, resolved_bodies.iter().cloned().zip(resolved_paths.iter().map(Vec::as_slice)), cmd)?;
    Ok(ResolvedBodies { bodies: resolved_bodies, placements: resolved_paths, warning: None })
}

/// When [`placed_bodies`] keeps the placement a body was picked at, once parts are placed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum KeepPlacement {
    /// Always.
    Always,
    /// Not for the active component's own bodies picked at its active placement: the copies are
    /// that component's bodies too, and every placement of it shows them.
    Elsewhere,
}

/// Whether every body `picked` (its own name, component and placement) is geometry of the active
/// component picked at the active placement. The feature is authored in that very frame, so the
/// copies need no placement to be made where they are shown, and stay bodies of the component.
/// With a placement they left it as soon as it was placed a second time, and only the first
/// placement showed them. A body in a frame of its own, moved into the component by an offset,
/// does need its placement.
fn picked_in_active_component(s: &Session, picked: &[(String, u64, Vec<u64>, bool)]) -> bool {
    let active = s.active_component;
    if active == 0 {
        return false;
    }
    let at = s.active_path();
    let state = s.model.state();
    picked.iter().all(|(own, component, path, _)| {
        *component == active
            && *path == at
            && state
                .bodies
                .iter()
                .any(|b| b.name == *own && b.component == active && s.doc.model_body_component(b) == active && s.doc.model_body_offset(b).is_none())
    })
}

/// Bodies picked where the viewport shows them: each world name ("Body1", "Body1 (Occ:2)"
/// for a further instance, or explicitly qualified "Body1 (Occ:1)") becomes its component's body
/// name, with the occurrence path of the placement it was picked at (where the copy goes). Names
/// stay as they are, and no placement is kept, while every body is in the active component and
/// every component in place, when one of them is not a body, or when `keep` needs none. Duplicate
/// picks of the same body at the same placement are refused, and bare names that resolve to the
/// first of several placements emit a warning naming all placements.
fn placed_bodies(s: &Session, names: Vec<String>, cmd: &str, keep: KeepPlacement) -> Result<ResolvedBodies> {
    if names.is_empty() {
        return Ok(ResolvedBodies { bodies: names, placements: Vec::new(), warning: None });
    }
    // Redefining a pattern or mirror of bodies saved with no placement, with its own names sent
    // back: each is a body of its component, copied wherever the part stands. Read as a shown name
    // it would resolve to the first placement and pin the copies there. Decided here, before the
    // skipped copies are keyed by placement.
    if let Some(FeatureKind::Pattern { bodies, placements, .. } | FeatureKind::Mirror { bodies, placements, .. }) =
        s.redefining.and_then(|id| s.doc.feature(id)).map(|feature| &feature.kind)
        && bodies.iter().map(AsRef::<str>::as_ref).eq(names.iter().map(String::as_str))
        // One left out for now is nowhere to be found: the stored placements stay.
        && (placements.is_empty() || !listed_and_left_out(s, &s.model.state()).is_empty())
    {
        let placements = placements.clone();
        return Ok(ResolvedBodies { bodies: names, placements, warning: None });
    }
    if s.doc.occurrences.is_empty() {
        let mut seen: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
        for name in &names {
            if !seen.insert(name.as_str()) {
                return Err(bad(cmd, format!("body `{name}` was listed more than once")));
            }
        }
        return Ok(ResolvedBodies { bodies: names, placements: Vec::new(), warning: None });
    }
    let frames = s.doc.body_frames_with_source(&s.model.state());
    let occ_names = occurrence_names(&s.doc);
    let mut picked: Vec<(String, u64, Vec<u64>, bool)> = Vec::with_capacity(names.len());
    // An edit that changes the list with an object left out for now in it: each object it keeps
    // stays where it was picked (the one left out is nowhere to be found now).
    let mut saved = saved_picks_beside_left_out(s, &names);
    // A placement the list names in full is that name's: a bare name beside it is another pick.
    saved.retain(|(own, path)| {
        !names.iter().filter(|n| *n != own).any(|n| {
            frames.iter().any(|(world, o, _, at, _)| {
                o == own && at == path && (world == n || qualified_body_name(&occ_names, o, at).as_deref() == Some(n.as_str()))
            })
        })
    });
    for name in &names {
        let kept = saved.iter().position(|(own, _)| own == name).map(|at| saved.swap_remove(at));
        if let Some((own, path)) = kept
            && let Some((component, _)) = s.doc.path_placement(&path)
        {
            picked.push((own, component, path, false));
            continue;
        }
        let Some(((_, own, component, path, _), bare)) = find_placed_frame(&occ_names, &frames, name, cmd)? else {
            return Ok(ResolvedBodies { bodies: names, placements: Vec::new(), warning: None });
        };
        picked.push((own.clone(), *component, path.clone(), bare));
    }
    let mut placement_counts: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for (_, own, ..) in &frames {
        *placement_counts.entry(own.as_str()).or_default() += 1;
    }
    let hint =
        if cmd == "solid.mirror" { "qualify each with its occurrence name or pass `placements`" } else { "qualify each with its occurrence name" };
    let mut seen: std::collections::BTreeSet<(&str, &[u64])> = std::collections::BTreeSet::new();
    for (own, _, path, _) in &picked {
        let count = placement_counts.get(own.as_str()).copied().unwrap_or(0);
        if !seen.insert((own.as_str(), path.as_slice())) {
            if count > 1 {
                let at = occurrence_path_label(&occ_names, path).unwrap_or_else(|| format!("{path:?}"));
                let choices = format_placement_choices(&occ_names, &frames, own);
                return Err(bad(cmd, format!("body `{own}` was listed more than once at the same placement (`{at}`); {hint} ({choices})")));
            }
            return Err(bad(cmd, format!("body `{own}` was listed more than once")));
        }
    }
    // Bare picks of the active component's own un-offset bodies target its definition directly
    // instead of pinning copies to its first placement (which would warn or lift copies out once
    // another occurrence is added).
    // One saved with placements keeps them through an edit: later features use its copy there.
    let pinned = s.redefining.and_then(|id| s.doc.feature(id)).is_some_and(
        |f| matches!(&f.kind, FeatureKind::Pattern { placements, .. } | FeatureKind::Mirror { placements, .. } if !placements.is_empty()),
    );
    if !pinned && picked.iter().all(|(own, component, _, bare)| *bare && *component == s.active_component && !s.doc.body_offsets.contains_key(own)) {
        let bodies = picked.into_iter().map(|(own, ..)| own).collect();
        return Ok(ResolvedBodies { bodies, placements: Vec::new(), warning: None });
    }
    let mut warnings = Vec::new();
    let mut warned_owns: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    for (own, _, path, bare) in &picked {
        let count = placement_counts.get(own.as_str()).copied().unwrap_or(0);
        if *bare && count > 1 && warned_owns.insert(own.as_str()) {
            let at = occurrence_path_label(&occ_names, path).unwrap_or_else(|| format!("{path:?}"));
            let choices = format_placement_choices(&occ_names, &frames, own);
            warnings.push(format!("body `{own}` appears in {count} placements ({choices}); used the first (`{at}`) — {hint} to choose another"));
        }
    }
    let warning = (!warnings.is_empty()).then(|| warnings.join("; "));
    if !crate::frames::placed(s) && picked.iter().all(|(_, component, _, _)| *component == s.active_component) {
        let bodies = picked.into_iter().map(|(own, ..)| own).collect();
        return Ok(ResolvedBodies { bodies, placements: Vec::new(), warning });
    }
    shown_as_placed(s, picked.iter().map(|(own, _, path, _)| (own.clone(), path.as_slice())), cmd)?;
    // An edit of a feature that saved placements keeps them: what follows it was made with its
    // copies where those put them.
    let saved_placements = matches!(
        s.redefining.and_then(|id| s.doc.feature(id)).map(|feature| &feature.kind),
        Some(FeatureKind::Pattern { placements, .. } | FeatureKind::Mirror { placements, .. }) if !placements.is_empty()
    );
    if keep == KeepPlacement::Elsewhere && !saved_placements && picked_in_active_component(s, &picked) {
        // No warning: every placement gets the copies, so none was chosen.
        let bodies = picked.into_iter().map(|(own, ..)| own).collect();
        return Ok(ResolvedBodies { bodies, placements: Vec::new(), warning: None });
    }
    let (bodies, placements) = picked.into_iter().map(|(own, _, path, _)| (own, path)).unzip();
    Ok(ResolvedBodies { bodies, placements, warning })
}

/// Refuses a picked placement (`what` names it, with its occurrence path from the root) that the
/// view shows elsewhere than the design places it: moved and not captured yet, or in an exploded
/// view. A body copied where a placement shows it and a placement patterned again both go by the
/// design's placement, so they are refused alike.
pub(super) fn shown_as_placed<'a>(s: &Session, picked: impl IntoIterator<Item = (String, &'a [u64])>, cmd: &str) -> Result<()> {
    let uncaptured = s.uncaptured_moves();
    for (what, path) in picked {
        if path.iter().any(|id| uncaptured.contains_key(id)) {
            return Err(bad(cmd, format!("`{what}` has a position that is not captured yet: Capture Position (component.capture_position) first")));
        }
        if moved_by_shown_view(s, path) {
            return Err(bad(cmd, format!("`{what}` is shown in an exploded view: show it assembled (explode.show with no view) first")));
        }
        if s.doc.path_is_posed(path) {
            return Err(bad(
                cmd,
                format!(
                    "`{what}` is inside a flexible occurrence of a linked subassembly that does not stand as its design has it: make the occurrence rigid (component.link_mode) first"
                ),
            ));
        }
    }
    Ok(())
}

/// Whether an exploded view shown now places an occurrence on `path` away from where the design
/// has it. A view that moves it nothing (an explode amount of 0, a zero move) leaves it as placed.
/// The shown placement is the view's arithmetic on the design's (its move, scaled, added), so it
/// is compared as placements are after a joint solve: within that rounding, not bit for bit.
fn moved_by_shown_view(s: &Session, path: &[u64]) -> bool {
    path.iter().enumerate().any(|(at, id)| {
        let Some(shown) = s.pending_moves.get(id) else {
            return false;
        };
        match s.doc.occurrences.iter().find(|o| o.id == *id) {
            Some(o) => solidcraft_doc::joints::placement_moved(&s.doc.posed_local(&path[..=at], o), shown),
            None => true,
        }
    })
}

/// The other name of an origin plane (`Top` for `XY`, `XY` for `Top`...), if `name` is one.
pub(super) fn origin_plane_alias(name: &str) -> Option<&'static str> {
    match name.trim().to_ascii_uppercase().as_str() {
        "XY" => Some("Top"),
        "TOP" => Some("XY"),
        "XZ" => Some("Front"),
        "FRONT" => Some("XZ"),
        "YZ" => Some("Right"),
        "RIGHT" => Some("YZ"),
        _ => None,
    }
}

/// A construction plane may not take an origin plane's name (`XY`, `Top`...): a plane
/// parameter could then mean either.
pub(super) fn check_plane_name(name: &str, cmd: &str) -> Result<()> {
    match plane_name_problem(name) {
        Some(why) => Err(bad(cmd, why)),
        None => Ok(()),
    }
}

/// What [`check_plane_name`] says about `name`, or `None` when a construction plane may take it.
pub(crate) fn plane_name_problem(name: &str) -> Option<String> {
    cad_values::Plane::named(name.trim()).map(|_| {
        format!("`{}` is reserved for an origin plane (XY, XZ, YZ, Top, Front, Right); give the construction plane another name", name.trim())
    })
}

/// The forms [`plane_param`] takes, for its messages.
pub(crate) const PLANE_FORMS: &str =
    "XY, XZ, YZ, a construction plane name or id, or {origin, normal} (origin coordinates may be length expressions)";

/// The plane an explicit plane object gives through `origin`, as [`plane_param`] reads it: from
/// `x_dir` and `y_dir` when both are points, else from `normal`; `None` when they don't make one.
pub(crate) fn explicit_plane(o: &Value, origin: Vec3) -> Option<cad_values::Plane> {
    match (o.get("x_dir").and_then(direction3), o.get("y_dir").and_then(direction3), o.get("normal").and_then(direction3)) {
        (Some(x), Some(y), _) => cad_values::Plane::new(origin, x, y),
        (_, _, Some(n)) => cad_values::Plane::from_normal(origin, n),
        _ => None,
    }
}

/// A plane reference from a parameter: an origin plane, a construction plane (by name or
/// feature id; kept by name, so the feature follows the plane when it changes), or an
/// explicit plane `{origin, x_dir, y_dir}` / `{origin, normal}`. Every command that takes a
/// plane reads it here.
pub(super) fn plane_param(s: &Session, v: Option<&Value>, cmd: &str) -> Result<solidcraft_doc::PlaneRef> {
    plane_param_named(s, v, cmd, "plane")
}

pub(super) fn plane_param_named(s: &Session, v: Option<&Value>, cmd: &str, key: &str) -> Result<solidcraft_doc::PlaneRef> {
    use solidcraft_doc::PlaneRef;
    const WANT: &str = PLANE_FORMS;
    // A construction plane by the one rule every name lookup follows (#11258, #28953).
    let is_plane = |f: &solidcraft_doc::Feature| matches!(f.kind, FeatureKind::ConstructionPlane { .. });
    let plane_named = |r: &str| s.doc.find_one_feature_in(r, Some(s.active_component), is_plane);
    let construction = |r: &str| match plane_named(r) {
        Ok(Some(f)) => Ok(PlaneRef::Construction { feature: f.id.into(), placement: None }),
        Ok(None) => match s.doc.find_feature(r) {
            Some(f) => Err(bad(cmd, format!("`{key}`: `{}` is not a construction plane (a plane is {WANT})", f.name))),
            None => Err(bad(cmd, format!("`{key}`: no plane `{r}` (a plane is {WANT})"))),
        },
        Err(ids) => {
            let ids = ids.iter().map(u64::to_string).collect::<Vec<_>>().join(", ");
            Err(bad(cmd, format!("`{key}`: several construction planes are called `{r}` (ids {ids}): give the plane's id")))
        }
    };
    match v {
        Some(Value::String(n)) if cad_values::Plane::named(n.trim()).is_some() => {
            if let Ok(Some(f)) = plane_named(n.trim()) {
                return Err(bad(
                    cmd,
                    format!(
                        "`{key}`: plane `{}` is ambiguous: an origin-plane alias and a construction plane; use `{}` for the origin plane, construction plane feature id {}, or an explicit {{origin, normal}} plane",
                        n.trim(),
                        origin_plane_alias(n).unwrap_or("XY"),
                        f.id
                    ),
                ));
            }
            Ok(PlaneRef::Origin { name: n.trim().to_ascii_uppercase() })
        }
        Some(Value::String(n)) => {
            // A construction plane feature by name first, so a name that looks like a datum key
            // still reaches it; a component origin plane is saved as its datum, so it follows
            // the placement instead of staying where it was picked.
            if !matches!(plane_named(n.trim()), Ok(None)) {
                return construction(n.trim());
            }
            match crate::origins::datum(n).filter(|d| matches!(d.item, DatumItem::XY | DatumItem::XZ | DatumItem::YZ)) {
                Some(datum) => Ok(PlaneRef::Datum { datum }),
                None => construction(n.trim()),
            }
        }
        Some(Value::Number(id)) => match id.as_u64() {
            Some(id) => construction(&id.to_string()),
            None => Err(bad(cmd, format!("`{key}` must be {WANT}"))),
        },
        Some(o @ Value::Object(_)) => {
            // The origin's coordinates are numbers or length expressions; expressions are kept,
            // so the plane follows its parameters.
            let origin = match o.get("origin") {
                None => point_expr(Vec3::ZERO),
                Some(_) => point_param(s, o, "origin", cmd)?.unwrap_or_else(|| point_expr(Vec3::ZERO)),
            };
            let at = |e: &str| s.doc.eval(e, Kind::Length).unwrap_or(0.0);
            let here = Vec3::new(at(&origin[0]), at(&origin[1]), at(&origin[2]));
            let plane = explicit_plane(o, here).ok_or_else(|| bad(cmd, format!("`{key}` needs x_dir and y_dir, or normal")))?;
            if origin.iter().all(|e| solidcraft_doc::expr::is_literal(e)) {
                return Ok(PlaneRef::Custom { plane });
            }
            Ok(PlaneRef::Placed { origin, x_dir: plane.x, y_dir: plane.y })
        }
        _ => Err(bad(cmd, format!("`{key}` must be {WANT}"))),
    }
}

fn plane_offset(s: &mut Session, p: &Value) -> Result<Value> {
    use solidcraft_doc::PlaneRef;
    let cmd = "construct.plane.offset";
    // Through a point, or at a distance along the base's normal.
    let through = match p.get("through").filter(|t| !t.is_null()) {
        Some(_) if p.get("offset").is_some_and(|o| !o.is_null()) => return Err(bad(cmd, "give `offset` or `through`, not both")),
        Some(t) => Some(super::construct::pick_ref(s, Some(t), cmd, "through")?),
        None => None,
    };
    let distance = match &through {
        Some(_) => Default::default(),
        None => {
            let d = req_expr(cmd, p, "offset")?;
            check_expr(s, &d, Kind::Length, cmd, "offset")?;
            d
        }
    };
    let offset = move |base: PlaneRef| match through {
        Some(point) => PlaneRef::ThroughPoint { base: Box::new(base), point: Box::new(point) },
        None => PlaneRef::Offset { base: Box::new(base), distance },
    };
    // A sketch: the plane it lies on, centred on its geometry, found again as the sketch changes.
    if let Some(sketch) = p.get("base").and_then(|b| b.get("sketch")) {
        if p.get("base").and_then(Value::as_object).is_some_and(|b| b.len() > 1) {
            return Err(bad(cmd, "a sketch base is {\"sketch\": id or name} alone"));
        }
        let sketch = sketch_id(s, Some(sketch), cmd, "base.sketch")?;
        let base = PlaneRef::Sketch { sketch: solidcraft_doc::SketchId(sketch) };
        return add_feature(s, p, FeatureKind::ConstructionPlane { plane: offset(base) });
    }
    // A planar body face: attached exactly, as a sketch on that face is, so the plane follows it,
    // with its origin at the face's middle. `centred: false` keeps it where the world origin
    // falls on the face, as Offset Planes made before had it, so editing one leaves it there.
    let centred = match p.get("centred") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(centred)) => *centred,
        Some(_) => return Err(bad(cmd, "`centred` must be true or false")),
    };
    if let Some(face) = p.get("base").filter(|b| b.get("face").is_some()) {
        let base = if centred { super::sketch::face::capture_centred(s, face, cmd)? } else { super::sketch::face::capture(s, face, cmd)? };
        super::sketch::face::capture_positions(s, &base)?;
        let mut plane = offset(base);
        if let PlaneRef::ThroughPoint { point, .. } = &mut plane {
            // The captured face is local already; only the separately picked point is world geometry.
            let mut kind = FeatureKind::ConstructionPoint { def: solidcraft_doc::construct::PointDef::At { point: (**point).clone() } };
            super::component::to_active_frame(s, &mut kind);
            if let FeatureKind::ConstructionPoint { def: solidcraft_doc::construct::PointDef::At { point: local } } = kind {
                **point = local;
            }
        }
        return add_feature_in(s, p, FeatureKind::ConstructionPlane { plane }, false);
    }
    let base = plane_param(s, p.get("base"), cmd)?;
    add_feature(s, p, FeatureKind::ConstructionPlane { plane: offset(base) })
}

fn plane_angle(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "construct.plane.at_angle";
    let base = p.get("base").filter(|b| !b.is_null());
    let sketch_line = p.get("axis").is_some_and(super::construct::is_sketch_curve_ref);
    if sketch_line && base.is_none() {
        return plane_angle_from_line(s, p, cmd);
    }
    // The plane follows the edge, face, sketch line or construction axis it turns about, or the
    // length expressions of an `{origin, dir}` axis's origin.
    let (axis_origin, axis_dir, line, axis_feature) = axis_line_exprs(s, p, cmd)?;
    let line = line.or_else(|| axis_feature.map(|feature| solidcraft_doc::construct::GeoRef::Axis { feature }));
    let angle = req_expr(cmd, p, "angle")?;
    check_expr(s, &angle, Kind::Angle, cmd, "angle")?;
    let line = line.map(Box::new);
    let axis_only = base.is_none() && matches!(line.as_deref(), None | Some(GeoRef::Axis { .. } | GeoRef::Datum { .. }));
    let direction_only = crate::params::bool_(p, "direction_only").unwrap_or(false);
    if axis_only && direction_only {
        return Err(bad(cmd, "`direction_only` needs `base`: give the plane to project the axis onto"));
    }
    // With `direction_only` the plane turns about the pivot and never reads the origin, so a
    // parameter in it would only block deleting that parameter.
    if direction_only && line.is_none() && axis_origin.iter().any(|c| !solidcraft_doc::expr::references(c.as_str()).is_empty()) {
        return Err(bad(cmd, "`axis.origin` is not used with `direction_only`: true, so it can't refer to parameters; give `pivot` instead"));
    }
    let pivot = match p.get("pivot").filter(|t| !t.is_null()) {
        Some(_) if !direction_only => return Err(bad(cmd, "`pivot` needs `direction_only`: true")),
        Some(t) => Some(Box::new(super::construct::pick_ref(s, Some(t), cmd, "pivot")?)),
        None => None,
    };
    if p.get("through_axis").is_some_and(|v| !v.is_boolean() && !v.is_null()) {
        return Err(bad(cmd, "`through_axis` must be true or false"));
    }
    let through_axis = axis_only || crate::params::bool_(p, "through_axis").unwrap_or(false);
    if through_axis && direction_only {
        return Err(bad(cmd, "`through_axis` and `direction_only` exclude each other: pick one"));
    }
    let along_line = line.as_deref().map_or(Ok(None), |line| runs_along_line(s, line, cmd))?;
    let at_angle = |base: solidcraft_doc::PlaneRef, line| solidcraft_doc::PlaneRef::AtAngle {
        base: Box::new(base),
        axis_origin,
        axis_dir,
        angle,
        line,
        direction_only,
        pivot,
        through_axis,
        auto_base: axis_only,
        along_line,
    };
    if axis_only {
        // A new plane uses world XY, carried into the component with the axis. Editing
        // in the component's frame keeps that original orientation.
        let base = if super::component::moves_into_active_frame(s) {
            solidcraft_doc::PlaneRef::Custom { plane: cad_values::Plane::XY }
        } else if let Some(solidcraft_doc::PlaneRef::AtAngle { base, auto_base: true, .. }) =
            s.redefining.and_then(|id| s.doc.feature(id)).and_then(|f| match &f.kind {
                FeatureKind::ConstructionPlane { plane } => Some(plane.support().unreversed().0),
                _ => None,
            })
        {
            (**base).clone()
        } else {
            solidcraft_doc::PlaneRef::Origin { name: "XY".into() }
        };
        return add_feature(s, p, FeatureKind::ConstructionPlane { plane: at_angle(base, line) });
    }
    // No reference plane, with a body edge as the axis: a flat face that meets the edge, so the
    // plane goes through the edge and the angle is measured from that face (#20233).
    let found;
    let base = match base {
        Some(base) => base,
        None => {
            let face = match line.as_deref() {
                Some(edge @ solidcraft_doc::construct::GeoRef::Edge { .. }) => {
                    // In the world, where the edge was named and where the face pick below is read.
                    solidcraft_doc::construct::flat_face_at_edge(&*s.world_state()?, edge).map_err(|e| bad(cmd, e.to_string()))?
                }
                _ => return Err(bad(cmd, "`base` is required for this pick: give the plane the angle is measured from")),
            };
            let (body, index, at) =
                face.ok_or_else(|| bad(cmd, "no flat face runs along this edge: give `base`, the plane the angle is measured from"))?;
            found = json!({"face": [at.x, at.y, at.z], "body": body, "index": index});
            &found
        }
    };
    // A planar body face: attached exactly, as a sketch on that face is, so the plane follows it.
    if base.get("face").is_some() {
        let face = base;
        let captured = super::sketch::face::capture(s, face, cmd)?;
        super::sketch::face::capture_positions(s, &captured)?;
        // The capture is already in the authoring frame, but the axis and the pivot are still
        // world geometry (#30211): move the plane without its base, then put the capture back.
        let mut kind = FeatureKind::ConstructionPlane { plane: at_angle(solidcraft_doc::PlaneRef::Origin { name: "XY".into() }, line) };
        super::component::to_active_frame(s, &mut kind);
        if let FeatureKind::ConstructionPlane { plane: solidcraft_doc::PlaneRef::AtAngle { base, .. } } = &mut kind {
            **base = captured;
        }
        return add_feature_in(s, p, kind, false);
    }
    let base = plane_param(s, Some(base), cmd)?;
    add_feature(s, p, FeatureKind::ConstructionPlane { plane: at_angle(base, line) })
}

/// Which way round a Plane at Angle turns about the sketch line `line` (`along_line` of the plane,
/// #38476): the way the plane being edited has while it keeps its line, else the way the component
/// it is made in gives the line now. `None` for another axis.
fn runs_along_line(s: &Session, line: &GeoRef, cmd: &str) -> Result<Option<bool>> {
    let kept = s.redefining.and_then(|id| s.doc.feature(id)).and_then(|f| match &f.kind {
        FeatureKind::ConstructionPlane { plane } => plane.along_line(line),
        _ => None,
    });
    if kept.is_some() {
        return Ok(kept);
    }
    // The plane is evaluated in its component's frame, whichever frame this command's picks are in.
    let into = if s.active_component == 0 { None } else { solidcraft_doc::mat_inverse(&s.active_component_frame()) };
    solidcraft_doc::construct::runs_along_line(&*s.world_state()?, line, into.as_ref()).map_err(|e| bad(cmd, format!("`axis`: {e}")))
}

/// Plane at Angle from one sketch line, with no `base` (#17274): through the line, square at 0
/// degrees to the line's sketch (`sketch_line_plane`), turned about the line by `angle`. Saved as
/// a perpendicular plane through the line, turned about the line, so both follow it.
fn plane_angle_from_line(s: &mut Session, p: &Value, cmd: &str) -> Result<Value> {
    let found = |e: solidcraft_doc::DocError| bad(cmd, format!("`axis`: {e}"));
    // The line as it is drawn now.
    let line = super::construct::geo(s, p.get("axis"), cmd, "axis")?;
    let (axis_origin, axis_dir) = solidcraft_doc::construct::model_axis_in(Some(&s.doc), &*s.world_state()?, &line, 0).map_err(found)?;
    for key in ["direction_only", "pivot"] {
        if p.get(key).is_some_and(|v| !v.is_null() && v != &Value::Bool(false)) {
            return Err(bad(cmd, format!("`{key}` needs `base`: a plane from one line turns about the line itself")));
        }
    }
    let angle = req_expr(cmd, p, "angle")?;
    check_expr(s, &angle, Kind::Angle, cmd, "angle")?;
    let reference = solidcraft_doc::construct::sketch_line_plane(&*s.world_state()?, &line).map_err(found)?;
    let axis_origin = solidcraft_doc::point_expr(axis_origin);
    let along_line = runs_along_line(s, &line, cmd)?;
    let plane = solidcraft_doc::PlaneRef::from_one_line(reference, line, axis_origin, axis_dir, angle).turning_along(along_line);
    add_feature(s, p, FeatureKind::ConstructionPlane { plane })
}

fn split_face(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.split_face";
    if p.get("face_bodies").filter(|v| !v.is_null()).is_some_and(|v| v.as_array().is_none_or(Vec::is_empty)) {
        return Err(bad(cmd, "`face_bodies` must be a non-empty list of body names"));
    }
    let face_bodies = string_list(cmd, p, "face_bodies")?;
    let (faces, picked) = if face_bodies.is_empty() {
        let faces = face_points(s, p, cmd)?;
        let picked = Some(faces_body(s, p, &faces));
        (faces, picked)
    } else {
        if p.get("body").is_some_and(|body| !body.is_null()) {
            return Err(bad(cmd, "give `body` or `face_bodies`, not both"));
        }
        let refs = p.get("faces").and_then(Value::as_array).ok_or_else(|| bad(cmd, "`faces` must be a list of points or face names"))?;
        if refs.len() != face_bodies.len() || refs.len() > 1000 {
            return Err(bad(cmd, "`face_bodies` must name one body per face, up to 1000 faces"));
        }
        let faces = refs
            .iter()
            .zip(&face_bodies)
            .map(|(value, body)| {
                if value.get("body").and_then(Value::as_str).is_some_and(|embedded| embedded != body) {
                    return Err(bad(cmd, "a face pick's body must match its entry in `face_bodies`"));
                }
                if s.model.state().body(body).is_none() {
                    return Err(bad(cmd, format!("no body `{body}`")));
                }
                super::face::face_ref(s, value, Some(body), cmd)
            })
            .collect::<Result<Vec<_>>>()?;
        (faces, None)
    };
    let body = picked.as_ref().and_then(|picked| picked.body.clone()).map(BodyName);
    let face_bodies: Vec<_> = face_bodies.into_iter().map(BodyName).collect();
    let xy = || solidcraft_doc::PlaneRef::Origin { name: "XY".into() };
    let kind = if let Some(t) = p.get("tool").filter(|t| !t.is_null()) {
        let tb = t.get("body").and_then(Value::as_str).ok_or_else(|| bad(cmd, "`tool.body` must name a body"))?.to_string();
        let point = t.get("point").and_then(crate::params::vec3).ok_or_else(|| bad(cmd, "`tool.point` must be [x, y, z] on the tool face"))?;
        FeatureKind::SplitFace {
            faces: faces.into_iter().map(FacePick).collect(),
            body,
            face_bodies,
            plane: xy(),
            tool: Some(solidcraft_doc::FaceAt { body: BodyName(tb), point: Position(point) }),
            sketch: None,
            loops: false,
            wires: Vec::new(),
            direction: None,
            drawn_polylines: false,
            whole_curves: false,
            swept_through: false,
        }
    } else if p.get("sketch").is_some_and(|v| !v.is_null()) {
        let sketch = sketch_id(s, p.get("sketch"), cmd, "sketch")?;
        let wires: Vec<String> = match p.get("wires").filter(|v| !v.is_null()) {
            None => Vec::new(),
            Some(Value::String(w)) => vec![w.clone()],
            Some(v) => {
                let list = v.as_array().filter(|a| a.len() <= 1000).ok_or_else(|| bad(cmd, "`wires` must list 3D curve ids"))?;
                list.iter()
                    .map(|x| x.as_str().map(str::to_string).ok_or_else(|| bad(cmd, "`wires` must list 3D curve ids")))
                    .collect::<Result<_>>()?
            }
        };
        if let Some(missing) = wires.iter().find(|w| super::sketch_store::read(&s.doc, sketch).is_ok_and(|sk| sk.wire_index(w).is_none())) {
            return Err(bad(cmd, format!("the sketch has no 3D curve `{missing}`")));
        }
        let direction = match p.get("direction").filter(|v| !v.is_null()) {
            None => None,
            Some(v) => {
                let d = direction3(v).ok_or_else(|| bad(cmd, "`direction` must be [x, y, z]"))?;
                // A direction however short or long, saved as given; refused only when zero.
                if solidcraft_doc::unit_direction(d).is_none() {
                    return Err(bad(cmd, "`direction` must not be zero"));
                }
                Some(Dir(d))
            }
        };
        FeatureKind::SplitFace {
            faces: faces.into_iter().map(FacePick).collect(),
            body,
            face_bodies,
            plane: xy(),
            tool: None,
            sketch: Some(SketchId(sketch)),
            loops: bool_(p, "loops").unwrap_or(false),
            wires,
            direction,
            drawn_polylines: false,
            whole_curves: true,
            swept_through: false,
        }
    } else {
        let plane = plane_param(s, p.get("plane"), cmd)?;
        FeatureKind::SplitFace {
            faces: faces.into_iter().map(FacePick).collect(),
            body,
            face_bodies,
            plane,
            tool: None,
            sketch: None,
            loops: false,
            wires: Vec::new(),
            direction: None,
            drawn_polylines: false,
            whole_curves: false,
            swept_through: false,
        }
    };
    match picked {
        Some(picked) => add_face_feature(&picked, s, p, kind),
        None => add_feature(s, p, kind),
    }
}

/// The most further bodies one Split Body call splits (`more_bodies`).
const MAX_SPLIT_MORE_BODIES: usize = 255;

/// Split Body, on one body or, with `more_bodies`, on several with the same tool: a feature for
/// each, so every body's split is edited, suppressed and deleted on its own, in one undo step.
/// Where one of them is refused none is split (#6422).
fn split_body(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.split_body";
    let more = string_list(cmd, p, "more_bodies")?;
    if more.is_empty() {
        return split_one_body(s, p);
    }
    let body = str_(p, "body").ok_or_else(|| bad(cmd, "`body` is required"))?;
    if s.redefining.is_some() {
        return Err(bad(cmd, "an edited split keeps to one body: split the others with a split of their own"));
    }
    if more.len() > MAX_SPLIT_MORE_BODIES {
        return Err(bad(cmd, format!("`more_bodies` takes at most {MAX_SPLIT_MORE_BODIES} bodies")));
    }
    for key in ["keep_name_at", "trim_piece", "name", "body_name", "body_names"] {
        if p.get(key).is_some_and(|v| !v.is_null()) {
            return Err(bad(cmd, format!("`{key}` is about one body's split, so it takes no `more_bodies`")));
        }
    }
    // Each body's own call, with the tool in the frame of its part, all read from the design as it
    // is before the first split. The body's name in the part is what the split keeps.
    let mut calls: Vec<(&str, String, Value)> = Vec::with_capacity(more.len() + 1);
    for name in std::iter::once(body).chain(more.iter().map(String::as_str)) {
        let mut one = p.clone();
        if let Some(map) = one.as_object_mut() {
            map.remove("more_bodies");
            map.insert("body".into(), json!(name));
        }
        let one = crate::frames::to_local(s, cmd, &one)?.unwrap_or(one);
        let own = str_(&one, "body").unwrap_or(name).to_string();
        if s.model.state().body(&own).is_none() {
            return Err(bad(cmd, format!("no body `{name}`")));
        }
        if calls.iter().any(|(_, before, _)| *before == own) {
            return Err(bad(cmd, format!("`{name}` is named twice")));
        }
        calls.push((name, own, one));
    }
    // A face of one of the bodies as the tool: that body last, as its split may cut the face.
    calls.sort_by_key(|(_, own, one)| one.get("tool").and_then(|t| t.get("body")).and_then(Value::as_str) == Some(own.as_str()));
    let mut whole: Option<Value> = None;
    for (name, _, one) in &calls {
        let reply = split_one_body(s, one).map_err(|e| match e {
            refused @ EngineError::BadParams { .. } => refused,
            failed => EngineError::Other(format!("`{name}`: {failed}")),
        })?;
        whole = Some(match whole {
            None => reply,
            Some(before) => joined_split_reply(&before, reply),
        });
    }
    whole.ok_or_else(|| bad(cmd, "`body` is required"))
}

/// The reply of several splits made by one call: the last one's, with the bodies, warnings, notes
/// and times of those before it.
fn joined_split_reply(before: &Value, mut last: Value) -> Value {
    for key in ["created_bodies", "changed_bodies", "removed_bodies"] {
        let names = |v: &Value| v.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
        let mut all = names(before);
        for name in names(&last) {
            if !all.contains(&name) {
                all.push(name);
            }
        }
        last[key] = Value::Array(all);
    }
    for key in ["warning", "note", "error"] {
        let texts: Vec<&str> = [before.get(key), last.get(key)].into_iter().flatten().filter_map(Value::as_str).collect();
        if !texts.is_empty() {
            last[key] = json!(texts.join("; "));
        }
    }
    if let (Some(a), Some(b)) = (before.get("ms").and_then(Value::as_f64), last.get("ms").and_then(Value::as_f64)) {
        last["ms"] = json!(a + b);
    }
    last
}

/// Split Body: the pieces past the first, new bodies of their own, take the body's physical
/// material, appearance and settings, as the pieces a cut leaves do (#30359, #41593).
fn split_one_body(s: &mut Session, p: &Value) -> Result<Value> {
    let before = s.model.state();
    let reply = split_body_feature(s, p)?;
    if let Some(body) = str_(p, "body") {
        let pieces = carry_looks_to_created(s, &reply, body);
        carry_painted_faces(s, &before, &pieces, &[])?;
        carry_plastic_rules(s, &pieces);
    }
    Ok(reply)
}

/// The Split Body feature `p` asks for, added to the timeline.
fn split_body_feature(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.split_body";
    let body = str_(p, "body").ok_or_else(|| bad(cmd, "`body` is required"))?.to_string();
    if s.model.state().body(&body).is_none() {
        return Err(bad(cmd, format!("no body `{body}`")));
    }
    // An edit of a split saved with both copies of a solid its tool passes by keeps them, for what is
    // built on them. A plane passes by nothing, so a split by one has no copies.
    let passed_by_once = match s.redefining.and_then(|id| s.doc.feature(id)).map(|f| &f.kind) {
        Some(FeatureKind::Split { passed_by_once: false, sketch: Some(sketch), line: Some(line), curves, extend, .. }) => {
            *extend && curves.is_empty() && solidcraft_doc::sketch_line_plane(&s.model.state(), sketch.0, line).is_ok()
        }
        Some(FeatureKind::Split { passed_by_once: false, tool, tool_plane, tool_body_features, .. }) => {
            *tool_plane || (tool.is_none() && tool_body_features.is_empty())
        }
        _ => true,
    };
    let keep_name_at = opt_vec3(cmd, p, "keep_name_at")?.map(Position);
    let trim_piece = p.get("trim_piece").filter(|piece| !piece.is_null());
    if let Some(planes) = p.get("trim_planes").filter(|planes| !planes.is_null()) {
        if trim_piece.is_some() && keep_name_at.is_some() {
            return Err(bad(cmd, "choose either keep_name_at for a split or trim_piece to retain just one piece"));
        }
        if [
            "plane",
            "tool",
            "tool_plane",
            "tool_sheet",
            "tool_faces",
            "tool_bodies",
            "tool_body_features",
            "sketch",
            "line",
            "curves",
            "extend",
            "whole_curves",
        ]
        .iter()
        .any(|key| p.get(*key).is_some_and(|value| !value.is_null()))
        {
            return Err(bad(cmd, "`trim_planes` takes the place of the other splitting tools"));
        }
        let planes = planes.as_array().ok_or_else(|| bad(cmd, "`trim_planes` must be a list of planes"))?;
        if !(1..=solidcraft_doc::MAX_PLANE_TRIM_PLANES).contains(&planes.len()) {
            return Err(bad(cmd, format!("`trim_planes` needs 1 to {} planes", solidcraft_doc::MAX_PLANE_TRIM_PLANES)));
        }
        let planes = planes
            .iter()
            .map(|value| {
                let Some(index) = value.get("saved_plane") else { return plane_param_named(s, Some(value), cmd, "trim_planes") };
                // The original reference is already in the feature's frame. Reusing it keeps
                // expressions and dependencies even when the dialog cannot describe the plane.
                let saved = s.redefining.and_then(|id| s.doc.feature(id));
                let Some(FeatureKind::Split { plane_trim: Some(trim), .. }) = saved.map(|f| &f.kind) else {
                    return Err(bad(cmd, "`saved_plane` needs a plane trim being edited"));
                };
                index
                    .as_u64()
                    .and_then(|i| usize::try_from(i).ok())
                    .filter(|_| value.as_object().is_some_and(|o| o.len() == 1))
                    .and_then(|i| trim.planes.get(i))
                    .cloned()
                    .ok_or_else(|| bad(cmd, "give only `saved_plane` with a zero-based index into the edited trim's planes"))
            })
            .collect::<Result<Vec<_>>>()?;
        let keep_piece = trim_piece
            .map(|value| {
                let piece: TrimPieceParams =
                    serde_json::from_value(value.clone()).map_err(|error| bad(cmd, format!("invalid `trim_piece` ({error})")))?;
                if piece.sides.len() != planes.len() {
                    return Err(bad(cmd, "`trim_piece.sides` needs one side per trim plane"));
                }
                Ok(solidcraft_doc::PlaneTrimPiece { sides: piece.sides, at: piece.at.map(|point| Position(point.0)) })
            })
            .transpose()?;
        return add_feature(
            s,
            p,
            FeatureKind::Split {
                body: BodyName(body),
                plane: solidcraft_doc::PlaneRef::Origin { name: "XY".into() },
                keep_name_at,
                plane_trim: Some(solidcraft_doc::PlaneTrim { planes, keep_piece }),
                tool: None,
                tool_plane: false,
                tool_sheet: SplitSheet::Extended,
                tool_faces: Vec::new(),
                tool_bodies: Vec::new(),
                tool_body_features: Vec::new(),
                sketch: None,
                line: None,
                curves: Vec::new(),
                extend: true,
                whole_curves: false,
                passed_by_once,
            },
        );
    }
    if trim_piece.is_some() {
        return Err(bad(cmd, "`trim_piece` needs `trim_planes`"));
    }
    // More surface bodies cut only with a face tool's whole surface body (#13303) or dynamic
    // `tool_body_features`: a plane or a sketch line would drop them.
    let face_tool = p.get("tool").is_some_and(|t| !t.is_null());
    let has_tool_body_features = p.get("tool_body_features").is_some_and(|v| !v.is_null());
    let lines = ["sketch", "line", "curves"].iter().any(|k| p.get(*k).is_some_and(|v| !v.is_null()));
    if p.get("tool_bodies").is_some_and(|v| !v.is_null()) && ((!face_tool && !has_tool_body_features) || lines) {
        return Err(bad(cmd, "`tool_bodies` needs a face `tool` or `tool_body_features` with `tool_sheet` \"body\""));
    }
    if has_tool_body_features && lines {
        return Err(bad(cmd, "`tool_body_features` cannot be combined with sketch curve tools"));
    }
    let tool_body_features = feature_body_refs(s, p, "tool_body_features", cmd)?;
    // Sketch curves as the tool: `sketch`, and `line` and/or `curves` (#1552, #7492). One straight
    // line splits as its plane; any other curve, or a chain, as the sheet it sweeps through the body.
    if lines {
        // Each key's form first, as the contract checks it, then what the design must hold.
        let line = match p.get("line").filter(|v| !v.is_null()) {
            None => None,
            Some(v) => Some(v.as_str().ok_or_else(|| bad(cmd, "`line` must name a curve of the sketch"))?.to_string()),
        };
        let mut curves: Vec<String> = match p.get("curves").filter(|v| !v.is_null()) {
            None => Vec::new(),
            Some(v) => v
                .as_array()
                .ok_or_else(|| bad(cmd, "`curves` must be a list of curve ids of the sketch"))?
                .iter()
                .map(|c| c.as_str().map(str::to_string).ok_or_else(|| bad(cmd, "`curves` must be a list of curve ids of the sketch")))
                .collect::<Result<_>>()?,
        };
        let extend = match p.get("extend").filter(|v| !v.is_null()) {
            None => true,
            Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`extend` must be true or false"))?,
        };
        let whole_curves = match p.get("whole_curves").filter(|v| !v.is_null()) {
            None => true,
            Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`whole_curves` must be true or false"))?,
        };
        let sketch = p.get("sketch").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "`sketch` must be a sketch feature id"))?;
        // One form saved: the chain's first curve is `line`, the rest `curves`, so Split Body's
        // dialog finds the tool again however the call gave it.
        let line = match line {
            Some(l) => l,
            None if curves.is_empty() => return Err(bad(cmd, "the sketch tool needs a curve: give `line` one, or `curves` a chain of them")),
            None => curves.remove(0),
        };
        if curves.len() + 1 > MAX_SPLIT_CURVES {
            return Err(bad(cmd, format!("a sketch tool takes at most {MAX_SPLIT_CURVES} curves")));
        }
        let ids: Vec<&String> = std::iter::once(&line).chain(&curves).collect();
        if ids.iter().enumerate().any(|(k, id)| ids.get(..k).is_some_and(|before| before.contains(id))) {
            return Err(bad(cmd, "a curve is named twice in the sketch tool"));
        }
        let st = s.model.state();
        let ss = st.sketch(sketch).ok_or_else(|| bad(cmd, format!("no sketch {sketch}")))?;
        for id in ids {
            if ss.sketch.curve_index(id).is_none() {
                return Err(bad(cmd, format!("no curve `{id}` in sketch {sketch}")));
            }
        }
        return add_feature(
            s,
            p,
            FeatureKind::Split {
                body: BodyName(body),
                plane: solidcraft_doc::PlaneRef::Origin { name: "XY".into() },
                keep_name_at,
                plane_trim: None,
                tool: None,
                tool_plane: false,
                tool_sheet: SplitSheet::Extended,
                tool_faces: Vec::new(),
                tool_bodies: Vec::new(),
                tool_body_features: Vec::new(),
                sketch: Some(solidcraft_doc::SketchId(sketch)),
                line: Some(line),
                curves,
                extend,
                whole_curves,
                passed_by_once,
            },
        );
    }
    // A face as the tool: `tool: {body, point}` (its surface extended); else a plane.
    if let Some(t) = p.get("tool").filter(|t| !t.is_null()) {
        let tb = t.get("body").and_then(Value::as_str).ok_or_else(|| bad(cmd, "`tool.body` must name a body"))?.to_string();
        let point = t.get("point").and_then(crate::params::vec3).ok_or_else(|| bad(cmd, "`tool.point` must be [x, y, z] on the tool face"))?;
        let st = s.model.state();
        let tbody = st.body(&tb).ok_or_else(|| bad(cmd, format!("no body `{tb}`")))?;
        if solidcraft_doc::appearance::face_index_at(tbody, point).is_none() {
            return Err(bad(cmd, "`tool.point` is not on a face of the tool body"));
        }
        let tool_plane = bool_(p, "tool_plane").unwrap_or(false);
        // What of the tool body cuts (#9305): the face extended, the picked faces, or the body.
        let tool_sheet = match p.get("tool_sheet").filter(|v| !v.is_null()) {
            None => SplitSheet::Extended,
            Some(v) => match v.as_str() {
                Some("extended") => SplitSheet::Extended,
                Some("faces") => SplitSheet::Faces,
                Some("body") => SplitSheet::Body,
                _ => return Err(bad(cmd, "`tool_sheet` must be \"extended\", \"faces\" or \"body\"")),
            },
        };
        let tool_faces = match p.get("tool_faces").filter(|v| !v.is_null()) {
            None => Vec::new(),
            Some(v) => {
                let points = v.as_array().ok_or_else(|| bad(cmd, "`tool_faces` must be a list of points [x, y, z]"))?;
                if points.len() > MAX_SPLIT_TOOL_FACES {
                    return Err(bad(cmd, format!("`tool_faces` takes at most {MAX_SPLIT_TOOL_FACES} points")));
                }
                let mut faces = Vec::with_capacity(points.len());
                for q in points {
                    let q = crate::params::vec3(q).ok_or_else(|| bad(cmd, "`tool_faces` must be a list of points [x, y, z]"))?;
                    if solidcraft_doc::appearance::face_index_at(tbody, q).is_none() {
                        return Err(bad(cmd, "a `tool_faces` point is not on a face of the tool body"));
                    }
                    faces.push(Position(q));
                }
                faces
            }
        };
        if tool_sheet != SplitSheet::Faces && !tool_faces.is_empty() {
            return Err(bad(cmd, "`tool_faces` needs `tool_sheet` \"faces\""));
        }
        if tool_plane && tool_sheet != SplitSheet::Extended {
            return Err(bad(cmd, "`tool_plane` splits with one face's plane, so it takes no `tool_sheet`"));
        }
        // More bodies that cut with the tool's, each whole (#13303).
        let tool_bodies = parse_split_tool_bodies(s, p, &body, Some(&tb), cmd)?;
        if tool_sheet != SplitSheet::Body && (!tool_bodies.is_empty() || !tool_body_features.is_empty()) {
            return Err(bad(cmd, "`tool_bodies` and `tool_body_features` need `tool_sheet` \"body\""));
        }
        return add_feature(
            s,
            p,
            FeatureKind::Split {
                body: BodyName(body),
                plane: solidcraft_doc::PlaneRef::Origin { name: "XY".into() },
                keep_name_at,
                plane_trim: None,
                tool: Some(solidcraft_doc::FaceAt { body: BodyName(tb), point: Position(point) }),
                tool_plane,
                tool_sheet,
                tool_faces,
                tool_bodies,
                tool_body_features,
                sketch: None,
                line: None,
                curves: Vec::new(),
                extend: true,
                whole_curves: false,
                passed_by_once,
            },
        );
    }
    if !tool_body_features.is_empty() {
        if bool_(p, "tool_plane").unwrap_or(false) {
            return Err(bad(cmd, "`tool_plane` splits with one face's plane, so it takes no `tool_body_features`"));
        }
        if p.get("tool_faces").is_some_and(|v| !v.is_null()) {
            return Err(bad(cmd, "`tool_faces` needs a face `tool` with `tool_sheet` \"faces\""));
        }
        let tool_sheet = match p.get("tool_sheet").filter(|v| !v.is_null()) {
            None => SplitSheet::Body,
            Some(v) if v.as_str() == Some("body") => SplitSheet::Body,
            _ => return Err(bad(cmd, "`tool_body_features` needs `tool_sheet` \"body\"")),
        };
        let tool_bodies = parse_split_tool_bodies(s, p, &body, None, cmd)?;
        return add_feature(
            s,
            p,
            FeatureKind::Split {
                body: BodyName(body),
                plane: solidcraft_doc::PlaneRef::Origin { name: "XY".into() },
                keep_name_at,
                plane_trim: None,
                tool: None,
                tool_plane: false,
                tool_sheet,
                tool_faces: Vec::new(),
                tool_bodies,
                tool_body_features,
                sketch: None,
                line: None,
                curves: Vec::new(),
                extend: true,
                whole_curves: false,
                passed_by_once,
            },
        );
    }
    if p.get("tool_bodies").is_some_and(|v| !v.is_null()) {
        return Err(bad(cmd, "`tool_bodies` needs a face `tool` or `tool_body_features` with `tool_sheet` \"body\""));
    }
    let plane = plane_param(s, p.get("plane"), cmd)?;
    add_feature(
        s,
        p,
        FeatureKind::Split {
            body: BodyName(body),
            plane,
            keep_name_at,
            plane_trim: None,
            tool: None,
            tool_plane: false,
            tool_sheet: SplitSheet::Extended,
            tool_faces: Vec::new(),
            tool_bodies: Vec::new(),
            tool_body_features: Vec::new(),
            sketch: None,
            line: None,
            curves: Vec::new(),
            extend: true,
            whole_curves: false,
            passed_by_once,
        },
    )
}

fn parse_split_tool_bodies(s: &mut Session, p: &Value, body: &str, primary: Option<&str>, cmd: &str) -> Result<Vec<BodyName>> {
    let Some(v) = p.get("tool_bodies").filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let st = s.model.state();
    let names = v.as_array().ok_or_else(|| bad(cmd, "`tool_bodies` must be a list of body names"))?;
    if names.len() > MAX_SPLIT_TOOL_BODIES {
        return Err(bad(cmd, format!("`tool_bodies` takes at most {MAX_SPLIT_TOOL_BODIES} bodies")));
    }
    let mut bodies: Vec<BodyName> = Vec::with_capacity(names.len());
    // A further placement's body (`Sheet (Part:2)`) keeps its name and cuts where its
    // occurrence puts it, as a combine's tool does (#20040); the model holds only a
    // component's first placement, the placed model the others.
    let further = names.iter().any(|n| n.as_str().is_some_and(|n| st.body(n).is_none()));
    let world = if further { Some(s.world_state()?) } else { None };
    for name in names {
        let name = name.as_str().ok_or_else(|| bad(cmd, "`tool_bodies` must be a list of body names"))?;
        if st.body(name).or_else(|| world.as_ref().and_then(|w| w.body(name))).is_none() {
            return Err(bad(cmd, format!("no body `{name}`")));
        }
        if name == body {
            return Err(bad(cmd, format!("`{body}` cannot split itself")));
        }
        if primary == Some(name) || bodies.iter().any(|b| b.as_ref() == name) {
            return Err(bad(cmd, format!("`{name}` is a splitting tool twice")));
        }
        bodies.push(BodyName(name.to_string()));
    }
    Ok(bodies)
}

/// The most sketch curves one Split Body chains (`curves`), as the surface features chain.
const MAX_SPLIT_CURVES: usize = 1000;

/// The most other faces one Split Body by faces takes (`tool_faces`).
const MAX_SPLIT_TOOL_FACES: usize = 1024;

/// The most other bodies one Split Body takes (`tool_bodies`).
const MAX_SPLIT_TOOL_BODIES: usize = 256;

/// The fits [`clearance_diameter`] knows (close, normal, loose, and their older names).
const CLEARANCE_FITS: [&str; 6] = ["close", "fine", "normal", "medium", "loose", "coarse"];

/// A value typed by the user, cut short for a message.
pub(super) fn brief(text: &str) -> String {
    const MAX: usize = 32;
    match text.char_indices().nth(MAX) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}

/// `head_gap`'s default: the room left each side of a cap screw's head and below it, in mm.
pub const HEAD_GAP_MM: f64 = 0.5;

/// The counterbore `head` makes for a cap screw of `size` (`M4`) with the default `head_gap`:
/// its diameter and depth in mm, as the Hole dialog shows them before the command runs. `None`
/// for a standard or a size the head tables do not have.
pub fn head_counterbore(standard: &str, size: &str) -> Option<(f64, f64)> {
    let (dk, k) = super::parts::cap_screw_head(standard, size).ok()?;
    let round = |x: f64| (x * 1e6).round() / 1e6;
    Some((round(dk + 2.0 * HEAD_GAP_MM), round(k + HEAD_GAP_MM)))
}

/// The countersink `head` makes for a countersunk screw of `size` (`M6`) with the default
/// `head_gap`: its diameter in mm (the angle is 90°), as the Hole dialog shows it before the
/// command runs. `None` for a standard that is not a countersunk head or a size it lacks.
pub fn head_countersink(standard: &str, size: &str) -> Option<f64> {
    let dk = super::parts::countersunk_head(standard, size)?.ok()?;
    Some(((dk + 2.0 * HEAD_GAP_MM) * 1e6).round() / 1e6)
}

/// The recess a screw's head sits in (`head` with `clearance`).
enum HeadRecess {
    /// A cap screw's (ISO 4762 socket head, ISO 7380-1 button head): diameter and depth.
    Counterbore(Expr, Expr),
    /// A countersunk screw's (ISO 10642): the 90° countersink's diameter at the face.
    Countersink(Expr),
}

/// The recess a screw's head sits in (`head` with `clearance`). A cap screw's head dk and k come
/// from the standard's table (ISO 4762 socket heads, ISO 7380-1 button heads, in `parts`), with
/// `head_gap` (default 0.5 mm) added each side and below. A countersunk head (ISO 10642) gets a
/// 90° countersink `head_gap` wider than its dk each side, so the head sits that far below the
/// face. A gap that names parameters is kept as an expression, so the recess follows them.
/// `None` without `head`. `bolt` is the bolt size `clearance` comes to now; `follows`, the text
/// parameter or words expression it was given as (#36051), if it was.
fn head_recess(s: &Session, cmd: &str, p: &Value, bolt: Option<&str>, follows: Option<&str>) -> Result<Option<HeadRecess>> {
    let head = match p.get("head") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(h)) => h.trim(),
        Some(_) => {
            return Err(bad(cmd, "`head` must be a text: `ISO 4762` (socket head), `ISO 7380-1` (button head) or `ISO 10642` (countersunk head)"));
        }
    };
    let size = bolt.ok_or_else(|| bad(cmd, "`head` needs `clearance`, the screw size the head belongs to (e.g. \"M4\")"))?;
    // The recess is sized once, for the bolt as it is now: a hole that follows a text parameter
    // (#36051) would leave it at the old bolt's head.
    if let Some(given) = follows {
        return Err(bad(
            cmd,
            format!(
                "`head` sizes the recess for the bolt as it is now ({size}), and it would not follow `{given}`: give the bolt size written out, or leave out `head` and give the recess's own sizes"
            ),
        ));
    }
    let countersunk = super::parts::countersunk_head(head, size).transpose().map_err(|e| bad(cmd, e))?;
    let (dk, k) = match countersunk {
        Some(dk) => (dk, 0.0),
        None => super::parts::cap_screw_head(head, size).map_err(|e| bad(cmd, e))?,
    };
    let gap = match (expr(p, "head_gap"), p.get("head_gap")) {
        (Some(g), _) => g,
        (None, None | Some(Value::Null)) => Expr::new(format!("{HEAD_GAP_MM} mm")),
        (None, v) => return Err(bad(cmd, format!("`head_gap` {}", expr_problem(v)))),
    };
    let g = built_length(s, gap.as_str()).map_err(|e| bad(cmd, format!("head_gap: {e}")))?;
    if !(0.0..=dk).contains(&g) {
        return Err(bad(cmd, format!("`head_gap` must be 0 to {dk} mm (the head's diameter), not {g}")));
    }
    let mm = |x: f64| format!("{} mm", (x * 1e6).round() / 1e6);
    let plain = solidcraft_doc::expr::references(gap.as_str()).is_empty();
    let gap = solidcraft_doc::expr::without_formula_marker(gap.as_str());
    let diameter = if plain { Expr::new(mm(dk + 2.0 * g)) } else { Expr::new(format!("{dk} mm + 2 * ({gap})")) };
    Ok(Some(match countersunk {
        Some(_) => HeadRecess::Countersink(diameter),
        None => HeadRecess::Counterbore(diameter, if plain { Expr::new(mm(k + g)) } else { Expr::new(format!("{k} mm + ({gap})")) }),
    }))
}

fn hole(s: &mut Session, p: &Value) -> Result<Value> {
    hole_with(s, p, "solid.hole", None)
}

/// A hole: `solid.hole`'s, or the mounting hole of press-in hardware (`sheet.hardware`, #17752),
/// which names its `hardware` and has no thread of its own.
pub(super) fn hole_with(s: &mut Session, p: &Value, cmd: &'static str, hardware: Option<solidcraft_doc::Hardware>) -> Result<Value> {
    // At sketch points: the holes go perpendicular to the sketch and follow its points.
    let points = match (p.get("sketch"), p.get("points"), p.get("position")) {
        (Some(_), Some(_), _) | (Some(_), None, None) => {
            let sketch = feature_sketch(s, p, cmd)?;
            // No points named: every sketch point (standalone points and circle centres, not
            // line or arc ends, not the origin).
            let ids = if p.get("points").is_some() { string_list(cmd, p, "points")? } else { sketch_hole_points(s, sketch) };
            // With no points named, an empty list is the sketch's: it is not built yet, or has
            // nothing to drill at (#31568).
            if ids.is_empty() && p.get("points").is_none() {
                // A sketch not built (suppressed, or past the history marker) has no points read:
                // it says which, and asks where neither is known.
                if s.model.state().sketch(sketch).is_none() {
                    let at = s.doc.features.iter().position(|f| f.id == sketch);
                    let why = if s.doc.feature(sketch).is_some_and(|f| f.suppressed) {
                        "the sketch is suppressed: unsuppress it to drill at its points"
                    } else if at.zip(s.doc.marker).is_some_and(|(at, marker)| at >= marker) {
                        "the sketch is past the history marker: move the marker after it to drill at its points"
                    } else {
                        "the sketch's points are not known yet (is it past the history marker?)"
                    };
                    return Err(bad(cmd, why));
                }
                return Err(bad(
                    cmd,
                    "the sketch has no points or circle centres to drill at (line and arc ends are not hole sites): add a point where each hole goes",
                ));
            }
            if ids.is_empty() || ids.len() > 10_000 {
                return Err(bad(cmd, "`points` must list 1…10000 sketch point ids"));
            }
            let st = s.model.state();
            let ss = st.sketch(sketch).ok_or_else(|| bad(cmd, "the sketch is not evaluated"))?;
            for id in &ids {
                if ss.sketch.point_by_ref(id).is_none() {
                    return Err(bad(cmd, format!("no point `{id}` in the sketch")));
                }
            }
            let n = ss.plane.normal();
            let first = ids.first().and_then(|id| ss.sketch.point_by_ref(id)).map(|q| ss.plane.to_world(q.pos)).unwrap_or_default();
            let flip = p.get("flip").and_then(Value::as_bool).unwrap_or(false);
            // A Single hole at one sketch point (#2110): it follows the point, drilled into the
            // face there rather than across the sketch.
            let single = p.get("single").and_then(Value::as_bool).unwrap_or(false);
            if single && (ids.len() != 1 || flip) {
                return Err(bad(cmd, "a `single` hole takes one sketch point and no `flip`"));
            }
            // With a `position` on a face as well, the point may lie off that face (#34771): the
            // hole is drilled where the point, moved along the hole's axis, meets the face.
            let onto_face = single && p.get("position").is_some_and(|v| !v.is_null());
            Some((solidcraft_doc::SketchPoints { sketch: SketchId(sketch), ids, flip, single, onto_face, legacy_face_roles: false }, first, -n))
        }
        _ => None,
    };
    let thread = str_(p, "thread").map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    // A value given for one of `diameter`, `thread` and `clearance` but of no usable kind (`true`, a
    // list, `6` for `M6`) is named, rather than said to be missing.
    let of_no_kind = |v: &Value| !matches!(v, Value::Null | Value::String(_));
    // A `thread` of no usable kind, with no diameter or clearance to size the hole by, is named
    // before the guards below that say `thread` is missing. Beside a usable size it is left alone.
    if p.get("thread").is_some_and(of_no_kind)
        && expr(p, "diameter").is_none()
        && !p.get("diameter").is_some_and(of_no_kind)
        && str_(p, "clearance").is_none_or(|c| c.trim().is_empty())
    {
        return Err(bad(cmd, "`thread` must be text, such as \"M6\""));
    }
    // The size the tapped thread comes to now: a text parameter or expression evaluated, a
    // designation as written.
    let evaluated_thread = thread.as_deref().map(|t| s.doc.eval_thread_designation(t, &s.doc.param_values().0));
    // The series the tapped thread is of: its key or the catalogue's name for it (blank: left
    // out). The designation must name a thread of it.
    let series = match str_(p, "series").map(str::trim).filter(|t| !t.is_empty()) {
        Some(named) => Some(super::threads::series_named(named).ok_or_else(|| bad(cmd, super::threads::unknown_series(named)))?),
        None => None,
    };
    if series.is_some() && thread.is_none() {
        return Err(bad(cmd, "`series` needs `thread` (the tapped hole's size)"));
    }
    let hand = match str_(p, "hand") {
        None | Some("right") => solidcraft_doc::thread_forms::ThreadHand::Right,
        Some("left") => solidcraft_doc::thread_forms::ThreadHand::Left,
        Some(h) => return Err(bad(cmd, format!("unknown hand `{h}` (right or left)"))),
    };
    if thread.is_none() && hand != solidcraft_doc::thread_forms::ThreadHand::Right {
        return Err(bad(cmd, "`hand` needs `thread` (a tapped hole)"));
    }
    // The tapped thread as the thread service reads it (one with an internal side), of the series
    // asked for: the size the thread comes to now.
    let tapped = match &evaluated_thread {
        Some(t) => {
            let tapped = super::threads::tapped_thread(t).map_err(|e| bad(cmd, e))?;
            if let Some(asked) = series {
                super::threads::check_series(&tapped, asked, t).map_err(|e| bad(cmd, e))?;
            }
            Some(tapped)
        }
        None => None,
    };
    // The tolerance class the thread service gives the thread's internal side (#16336): checked
    // here, saved as written; a class that isn't text is refused. The thread names its size alone
    // ([`super::threads::tapped_thread`]).
    let thread_class = match p.get("thread_class") {
        None | Some(Value::Null) => None,
        Some(Value::String(c)) => Some(c.trim().to_string()).filter(|c| !c.is_empty()),
        Some(_) => return Err(bad(cmd, "`thread_class` must be text, such as \"6H\"")),
    };
    match (&thread_class, &tapped) {
        (None, _) => {}
        (Some(_), None) => return Err(bad(cmd, "`thread_class` needs `thread` (a tapped hole)")),
        (Some(class), Some(tapped)) => tapped.check_tapped_class(class).map_err(|e| bad(cmd, e))?,
    }
    let thread_depth = match p.get("thread_depth") {
        None | Some(Value::Null) => None,
        Some(_) => Some(req_expr(cmd, p, "thread_depth")?),
    };
    let old_surface_start = p.get("old_surface_start").and_then(Value::as_bool).unwrap_or(false);
    let mirror_outward = p.get("mirror_outward").and_then(Value::as_bool).unwrap_or(false);
    let measure_from = match p.get("measure_from") {
        None | Some(Value::Null) => solidcraft_doc::HoleMeasure::EntryFace,
        Some(Value::String(m)) if m == "entry_face" => solidcraft_doc::HoleMeasure::EntryFace,
        Some(Value::String(m)) if m == "position" => solidcraft_doc::HoleMeasure::Position,
        Some(_) => return Err(bad(cmd, "`measure_from` must be \"entry_face\" or \"position\"")),
    };
    let modeled = p.get("modeled").and_then(Value::as_bool).unwrap_or(false);
    if modeled && thread.is_none() {
        return Err(bad(cmd, "`modeled` needs `thread` (a tapped hole)"));
    }
    let ease_out = runout_param(s, p, cmd, "ease_out")?;
    if ease_out.is_some() && !modeled {
        return Err(bad(cmd, "`ease_out` is cut only on a modelled thread (`modeled: true`)"));
    }
    if let Some(d) = &thread_depth {
        if thread.is_none() {
            return Err(bad(cmd, "`thread_depth` requires `thread` (a tapped hole)"));
        }
        let depth = built_length(s, d).map_err(|e| bad(cmd, format!("`thread_depth`: {e}")))?;
        if !depth.is_finite() || depth <= 0.0 {
            return Err(bad(cmd, "`thread_depth` must be finite and positive"));
        }
    }
    // A position given as length expressions (#1678), say `["leg_h*0.4", "width/2", "t"]`: kept,
    // so the hole follows the parameters; drilled where they evaluate now.
    let at: Option<solidcraft_doc::PointExpr> = match p.get("position").and_then(Value::as_array) {
        Some(a) if points.is_none() && a.len() == 3 && a.iter().any(Value::is_string) => {
            let mut coords = Vec::with_capacity(3);
            for v in a {
                let e = match v {
                    Value::String(x) => x.trim().to_string(),
                    Value::Number(n) => n.to_string(),
                    _ => return Err(bad(cmd, "`position` must be [x, y, z]: numbers or length expressions")),
                };
                check_expr(s, &e, Kind::Length, cmd, "position")?;
                coords.push(solidcraft_doc::Expr::new(e));
            }
            let [x, y, z]: [solidcraft_doc::Expr; 3] = coords.try_into().map_err(|_| bad(cmd, "`position` must be [x, y, z]"))?;
            Some([x, y, z])
        }
        _ => None,
    };
    let at_value = match &at {
        Some([x, y, z]) => {
            let c = |e: &solidcraft_doc::Expr| typed(e).and_then(|()| built_length(s, e)).map_err(|e| bad(cmd, format!("`position`: {e}")));
            Some(Vec3::new(c(x)?, c(y)?, c(z)?)).filter(|v| v.is_finite())
        }
        None => None,
    };
    // Reference edges (#37): the centre sits at these distances from straight edges of its face.
    let references = hole_reference_params(s, p, cmd)?;
    if !references.is_empty() && (points.is_some() || at.is_some()) {
        return Err(bad(cmd, "`references` place a hole by its `position` given as numbers, not at sketch points or length expressions"));
    }
    if !references.is_empty() && measure_from == solidcraft_doc::HoleMeasure::Position {
        return Err(bad(cmd, "`references` put the hole's centre on its face's plane, so they can't go with `measure_from: \"position\"`"));
    }
    let position = match (&points, at_value.or_else(|| p.get("position").and_then(vec3))) {
        (Some((_, first, _)), None) => *first,
        (_, Some(x)) => x,
        (None, None) => return Err(bad(cmd, "`position` must be [x, y, z], numbers or length expressions (or give `sketch` and `points`)")),
    };
    let from_position = match p.get("from_position") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`from_position` must be a boolean"))?,
    };
    if from_position {
        if p.get("to").is_some() {
            return Err(bad(cmd, "`from_position` cannot be combined with `to`"));
        }
        if points.is_some() || !references.is_empty() {
            return Err(bad(cmd, "`from_position` needs `position` without sketch points or reference edges"));
        }
    }
    let body = hole_body(s, p, cmd)?;
    let depth = expr(p, "depth");
    // A depth that is given but not read (a number past the range of numeric parameters, or a
    // bad text) is never "no depth": that would drill through all, or call the position off the
    // part.
    if depth.is_none()
        && let Some(given) = p.get("depth").filter(|v| !v.is_null() && !v.as_str().is_some_and(|t| t.trim().is_empty()))
    {
        return Err(bad(cmd, format!("`depth` {}", expr_problem(Some(given)))));
    }
    // Read a pick before reference edges move it. A point that has no body frame can coincide
    // with an unrelated body's face in the definition state; look at placed geometry instead.
    let onto_face = points.as_ref().is_some_and(|(sp, _, _)| sp.onto_face);
    let picked = if points.is_none() || onto_face { picked_bodies(s, position) } else { None };
    let can_snap = p.get("direction").is_some_and(|v| !v.is_null()) && (depth.is_some() || p.get("to").is_some());
    let world_position = || {
        if crate::frames::mapped() { solidcraft_doc::apply_point(&s.active_component_frame(), position) } else { position }
    };
    let unbound_world = if can_snap && picked.is_none() && references.is_empty() {
        crate::frames::picked_world(position, 0).or_else(|| (at.is_some() && crate::frames::placed(s)).then(world_position))
    } else {
        None
    };
    // On a face, in the air or inside: decided on the exact faces, never the display mesh, whose
    // reach grows with the part (a start 6 mm over a 2 m plate would count as on its top), and on
    // the placed bodies where the position is in the world: a moved component's body is not where
    // its definition puts it, and another component's body can be there instead.
    let off_face = !from_position
        && points.is_none()
        && match unbound_world {
            Some(world) => super::face::bodies_on_boundary(&*s.world_state()?, world).is_empty(),
            // A pick on a placed body reaches here in that body's frame; where it was picked is
            // the world point. A point not picked on a face is in the active component's frame.
            None => !solidcraft_doc::on_a_face_exactly(&*s.world_state()?, crate::frames::picked_world(position, 0).unwrap_or_else(world_position)),
        };
    // A hole measured from its position (`measure_from`) keeps its own rule: the start is snapped
    // onto the face its axis meets and the depths are counted from the position.
    let position_in_component = from_position
        || (measure_from == solidcraft_doc::HoleMeasure::EntryFace && points.is_none() && picked.is_none() && (off_face || unbound_world.is_some()));
    let no_face = || {
        bad(cmd, format!("`position` [{}, {}, {}] is not on a face of a body; pick a point on the face to drill", position.x, position.y, position.z))
    };
    // A pick off the part with the legacy implicit through-all extent remains a refusal.
    // With an explicit extent and direction, evaluation can trace the axis to the first face. A
    // hole measured from its position (`measure_from`) may lie off the face, above it or inside
    // the body: it still starts at the face its axis meets, `direction` saying which way.
    if off_face && !can_snap && measure_from == solidcraft_doc::HoleMeasure::EntryFace {
        return Err(no_face());
    }
    // A Single hole drilled onto its face (#34771): `position` picks that face.
    if onto_face && !solidcraft_doc::on_a_face_exactly(&*s.world_state()?, crate::frames::picked_world(position, 0).unwrap_or_else(world_position)) {
        return Err(no_face());
    }
    // Ordinary sketch-point holes use the sketch normal and ignore this input.
    let supplied_direction = match p.get("direction").filter(|v| !v.is_null()) {
        Some(v) => match hole_direction_param(s, v, cmd) {
            Ok(d) => Some(d),
            Err(e) if points.as_ref().is_none_or(|(sp, _, _)| sp.single) => return Err(e),
            Err(_) => None,
        },
        None => None,
    };
    let (direction_exprs, direction) = match (supplied_direction, &points) {
        (None, Some((sp, _, d))) if !sp.single => (solidcraft_doc::dir_expr(*d), *d),
        (d, _) => match d {
            Some(d) => d,
            None if from_position => {
                let on_face = !super::face::bodies_on_boundary(&*s.world_state()?, world_position()).is_empty();
                let why = if on_face { "`position` is already on a face. Omit `from_position`" } else { "`from_position` needs `direction`" };
                return Err(bad(cmd, why));
            }
            None => {
                // Into the face the position lies on: against the outward normal of the face
                // nearest it (planar or curved), as it faces out of its own body. A hole that
                // names the bodies it drills goes by the face of one of them where one passes
                // through the position, never that of a body touching it there (#12066). A `body`
                // is the one the position was picked on, so its face decides among them (#36994).
                let named = match &body {
                    Some(body) => vec![body.clone()],
                    None => match string_list(cmd, p, "participants")? {
                        v if v.is_empty() => string_list(cmd, p, "targets")?,
                        v => v,
                    },
                };
                let target_features = feature_body_refs(s, p, "target_features", cmd)?;
                let resolved_scope =
                    (!named.iter().any(|b| b == "*") && !target_features.is_empty()).then(|| resolved_body_names(s, &named, &target_features));
                let scope: &[String] = if named.iter().any(|b| b == "*") {
                    &[]
                } else if let Some(resolved) = resolved_scope.as_deref() {
                    resolved
                } else if named.is_empty()
                    && let Some(under) = &picked
                {
                    under
                } else {
                    &named
                };
                let st = s.model.state();
                let d = solidcraft_doc::hole_direction_at(&st, position, scope).ok_or_else(|| {
                    // A mesh body has no faces: name it and the way out, not `direction` (#31200).
                    let why = solidcraft_doc::construct::mesh_pick_refusal(&st, position);
                    bad(cmd, why.as_deref().unwrap_or("no face at `position`; give `direction`"))
                })?;
                (solidcraft_doc::dir_expr(d), d)
            }
        },
    };
    // Placed by its reference edges: drilled where their distances put it, which `position`
    // then keeps. The edges must be straight edges at the given points, and cross.
    let position = if references.is_empty() { position } else { referenced_centre(s, cmd, &references, position, direction)? };
    // The diameter: given, or the tapped thread's drill as the thread service gives it, or an ISO
    // 273 clearance hole for a bolt size (close, normal or loose fit).
    // A diameter number out of range says so, rather than that none was given (#9625).
    if matches!(p.get("diameter"), Some(Value::Number(_))) && expr(p, "diameter").is_none() {
        return Err(bad(cmd, format!("`diameter` {}", expr_problem(p.get("diameter")))));
    }
    // A drill left to a thread given as a text parameter or expression follows the size the
    // thread comes to on every rebuild; a drill given, or a literal size's, stays as saved.
    let auto_thread_diameter =
        expr(p, "diameter").is_none() && str_(p, "clearance").is_none() && thread.as_deref().is_some_and(|t| solidcraft_doc::read_thread(t).is_err());
    // A bolt size given as a text parameter or words expression (#36051), as `thread` takes one:
    // the size it comes to now, and the hole follows it when its diameter is the table's. One
    // written out (or one that comes to nothing) is the size as written.
    let given_bolt = str_(p, "clearance").map(str::trim);
    let follows = given_bolt.filter(|c| !solidcraft_doc::hole_clearance::is_written_size(c));
    let bolt = match (given_bolt, follows) {
        (Some(_), Some(c)) => match s.doc.hole_bolt_size(c, &s.doc.param_values().0) {
            Ok(now) => Some(now).filter(|now| now != c),
            // No parameter's name nor an expression that comes to a size: the size as written, as
            // before (`M5x16mm` is M5, as the table reads it).
            Err(_) => None,
        },
        _ => None,
    };
    let follows = follows.filter(|_| bolt.is_some());
    let bolt = bolt.as_deref().or(given_bolt);
    // A blank `clearance` with no thread beside it sizes nothing: the size is missing.
    let sized_by = bolt.filter(|c| !c.is_empty() || tapped.is_some());
    let diameter = match (expr(p, "diameter"), &tapped, sized_by) {
        (Some(d), _, _) => d,
        (None, _, Some(c)) => {
            let fit = str_(p, "fit").unwrap_or("normal").to_ascii_lowercase();
            // An unknown fit is not an unknown bolt size (#9625).
            if !CLEARANCE_FITS.contains(&fit.as_str()) {
                return Err(bad(cmd, format!("`fit` must be close, normal or loose, not `{}`", brief(&fit))));
            }
            let d = clearance_diameter(c, &fit).ok_or_else(|| bad(cmd, format!("no clearance hole for `{c}` ({fit} fit): M1.6 to M64")))?;
            Expr::new(format!("{d} mm"))
        }
        (None, Some(tapped), None) => Expr::new(format!("{} mm", tapped.tap_drill().map_err(|e| bad(cmd, e))?)),
        (None, None, None) => {
            // Nothing to size the hole by. A value given for one of the three but of no usable kind
            // (`true`, a list, `6` for `M6`) is named, rather than said to be missing.
            if p.get("diameter").is_some_and(of_no_kind) {
                return Err(bad(cmd, format!("`diameter` {}", expr_problem(p.get("diameter")))));
            }
            if let Some(key) = ["thread", "clearance"].into_iter().find(|k| p.get(k).is_some_and(of_no_kind)) {
                return Err(bad(cmd, format!("`{key}` must be text, such as \"M6\"")));
            }
            return Err(bad(cmd, "needs `diameter`, `thread` (a tapped hole) or `clearance` (a bolt size)"));
        }
    };
    // A bare diameter is in the design's unit, as the hole keeps it: the drill is checked at that size.
    let diameter: Expr = s.doc.with_design_unit(&diameter, Kind::Length).into();
    check_expr(s, &diameter, Kind::Length, cmd, "diameter")?;
    // A tapped hole drilled to another size than the thread service's drill, a `diameter` given or
    // a bolt's `clearance` hole: one the thread takes in the hole's tolerance class, the drills the
    // thread service gives it (the internal thread's minor diameter: the class's limits of it, else
    // from the basic minor diameter to the drill).
    if let Some(tapped) = &tapped
        && (expr(p, "diameter").is_some() || str_(p, "clearance").is_some())
    {
        let given = built_length(s, &diameter).map_err(|e| bad(cmd, format!("`diameter`: {e}")))?;
        tapped.check_drill(given, thread_class.as_deref()).map_err(|e| bad(cmd, e))?;
    }
    if let Some(d) = &depth {
        check_expr(s, d, Kind::Length, cmd, "depth")?;
    }
    // A seat's size; one with a thousands separator would be cut at another size (#38718).
    let get = |k: &str| -> Result<Expr> {
        let e = req_expr(cmd, p, k)?;
        typed(&e).map_err(|why| bad(cmd, format!("{k}: {why}")))?;
        Ok(e)
    };
    // Given but unreadable (`true`, a list, an empty text): refused, never a plain counterbore.
    let bridge = match (expr(p, "bridge"), p.get("bridge")) {
        (Some(b), _) => Some(b),
        (None, None | Some(Value::Null)) => None,
        (None, v) => return Err(bad(cmd, format!("`bridge` {}", expr_problem(v)))),
    };
    // As `bridge`: a wall that was asked for and cannot be read is refused, never left unchecked.
    let min_wall = match (expr(p, "min_wall"), p.get("min_wall")) {
        (Some(w), _) => {
            let v = built_length(s, w.as_str()).map_err(|why| bad(cmd, format!("min_wall: {why}")))?;
            if !(v > 0.0) {
                return Err(bad(cmd, "`min_wall` must be more than 0"));
            }
            Some(w)
        }
        (None, None | Some(Value::Null)) => None,
        (None, v) => return Err(bad(cmd, format!("`min_wall` {}", expr_problem(v)))),
    };
    // Given but unreadable (`true`, a list, an empty text): refused, never a plain countersink.
    let head_clearance = match (expr(p, "head_clearance"), p.get("head_clearance")) {
        (Some(hc), _) => Some(hc),
        (None, None | Some(Value::Null)) => None,
        (None, v) => return Err(bad(cmd, format!("`head_clearance` {}", expr_problem(v)))),
    };
    // A counterbore or countersink sized to the screw's head: `head` with `clearance`.
    let head = head_recess(s, cmd, p, bolt, follows.filter(|_| tapped.is_none()))?;
    let head_type = match &head {
        Some(HeadRecess::Counterbore(..)) => Some("counterbore"),
        Some(HeadRecess::Countersink(_)) => Some("countersink"),
        None => None,
    };
    if let (Some(wanted), Some(given)) = (head_type, str_(p, "type"))
        && given != wanted
    {
        return Err(bad(
            cmd,
            format!(
                "this `head` needs `type: {wanted}` (the default with it): a cap screw's head sits in a counterbore, a countersunk head (ISO 10642) in a countersink"
            ),
        ));
    }
    // Drill tip angle: accepted on (0.115°, 180°], with 180° producing a flat bottom (#9088).
    let tip_angle = match p.get("tip_angle") {
        None | Some(Value::Null) => None,
        Some(Value::String(t)) if t.trim().is_empty() => None,
        Some(_) => Some(req_expr(cmd, p, "tip_angle")?),
    };
    if let Some(t) = &tip_angle {
        check_hole_tip_angle(s, t, cmd)?;
    }
    let kind = match str_(p, "type").unwrap_or(head_type.unwrap_or("simple")) {
        "simple" => match tip_angle {
            Some(t) if depth.is_some() => solidcraft_doc::HoleKind::Drilled { tip_angle: t },
            _ => solidcraft_doc::HoleKind::Simple,
        },
        "drilled" => solidcraft_doc::HoleKind::Drilled { tip_angle: tip_angle.unwrap_or_else(|| "118 deg".into()) },
        "counterbore" => {
            // Sized to the screw's head unless given; a value given, even a bad one, is checked.
            let given = |k: &str| !matches!(p.get(k), None | Some(Value::Null));
            let (cb_diameter, cb_depth) = match &head {
                Some(HeadRecess::Counterbore(d, h)) => {
                    (if given("cb_diameter") { get("cb_diameter")? } else { d.clone() }, if given("cb_depth") { get("cb_depth")? } else { h.clone() })
                }
                _ => (get("cb_diameter")?, get("cb_depth")?),
            };
            solidcraft_doc::HoleKind::Counterbore { cb_diameter, cb_depth, tip_angle, bridge: bridge.clone() }
        }
        "countersink" => solidcraft_doc::HoleKind::Countersink {
            // Sized to the screw's head unless given; a value given, even a bad one, is checked.
            cs_diameter: match &head {
                Some(HeadRecess::Countersink(d)) if matches!(p.get("cs_diameter"), None | Some(Value::Null)) => d.clone(),
                _ => get("cs_diameter")?,
            },
            // The default only when no angle is given: a supplied one out of range is refused (#9625).
            cs_angle: match p.get("cs_angle") {
                None | Some(Value::Null) => "90 deg".into(),
                Some(Value::String(t)) if t.trim().is_empty() => "90 deg".into(),
                Some(_) => get("cs_angle")?,
            },
            tip_angle,
            head_clearance: head_clearance.clone(),
        },
        other => return Err(bad(cmd, format!("unknown hole type `{other}`"))),
    };
    match (&kind, &bridge) {
        (solidcraft_doc::HoleKind::Counterbore { .. }, Some(b)) => check_expr(s, b, Kind::Length, cmd, "bridge")?,
        (_, Some(_)) => return Err(bad(cmd, "`bridge` needs `type: counterbore`")),
        _ => {}
    }
    match (&kind, &head_clearance) {
        (solidcraft_doc::HoleKind::Countersink { .. }, Some(hc)) => {
            let v = built_length(s, hc).map_err(|err| bad(cmd, format!("head_clearance: {err}")))?;
            if !(v >= 0.0 && v.is_finite()) {
                return Err(bad(cmd, "`head_clearance` must be non-negative"));
            }
        }
        (_, Some(_)) => return Err(bad(cmd, "head_clearance needs type: countersink")),
        _ => {}
    }
    let far = hole_far_seat(s, cmd, p, &kind)?;
    // A print allowance on the diameter (#36051): a length, negative to drill smaller, kept as
    // given so the hole follows its parameters. A recess sized to the screw's head grows by it
    // too; one whose diameter is given keeps it. A modelled thread sets its own wall: none there.
    let allowance = match p.get("allowance") {
        None | Some(Value::Null) => None,
        Some(Value::String(t)) if t.trim().is_empty() => None,
        Some(_) => Some(req_expr(cmd, p, "allowance")?),
    };
    if let Some(a) = &allowance {
        if thread.is_some() && modeled {
            return Err(bad(cmd, solidcraft_doc::HOLE_ALLOWANCE_MODELLED));
        }
        check_expr(s, a, Kind::Length, cmd, "allowance")?;
    }
    // The recess diameter the screw's head gave, none of it given (#36051): the record a recess,
    // near or far (`far: "same"`), grows by the allowance from while its diameter is still it.
    let given = |k: &str| !matches!(p.get(k), None | Some(Value::Null));
    let head_diameter = match (&head, &kind) {
        (Some(HeadRecess::Counterbore(..)), solidcraft_doc::HoleKind::Counterbore { cb_diameter: w, .. }) if !given("cb_diameter") => Some(w),
        (Some(HeadRecess::Countersink(_)), solidcraft_doc::HoleKind::Countersink { cs_diameter: w, .. }) if !given("cs_diameter") => Some(w),
        _ => None,
    }
    .map(|w| w.as_str().to_string());
    let far_head_diameter = head_diameter.clone().filter(|_| far.is_some() && p.get("far").and_then(Value::as_str) == Some("same"));
    // What a clearance hole was sized from, kept so that an edit can size it again for another bolt
    // (#17948): a size and fit the table has (a diameter given with them is the hole's own), and
    // the head its recess was sized to.
    // A tapped hole is the thread's, whatever it was drilled to: it has none, but for a recess its
    // screw's head sized, which grows by the allowance as a clearance hole's does. The head is kept
    // even when the recess's sizes were all given, so Edit Hole shows the head they were typed over.
    // A bolt given as a text parameter is kept as given, with the diameter the table gave: the
    // hole follows it while its diameter is that text, and a diameter given is its own (#36051).
    let clearance = bolt.filter(|_| tapped.is_none() || head_diameter.is_some()).and_then(|size| {
        let fit = str_(p, "fit").unwrap_or("normal").to_ascii_lowercase();
        clearance_diameter(size, &fit)?;
        let table_diameter = follows.filter(|_| expr(p, "diameter").is_none() && tapped.is_none()).map(|_| diameter.as_str().to_string());
        let size = match follows.filter(|_| tapped.is_none()) {
            Some(given) => given.to_string(),
            None => clearance_size_name(size)?,
        };
        // The fit by the name the Hole window lists it under.
        let fit = match fit.as_str() {
            "fine" => "close".to_string(),
            "medium" => "normal".to_string(),
            "coarse" => "loose".to_string(),
            _ => fit,
        };
        let head = head.as_ref().and_then(|_| str_(p, "head")).and_then(super::parts::head_standard).map(str::to_string);
        Some(solidcraft_doc::HoleClearance { size, fit, head, table_diameter, head_diameter, far_head_diameter })
    });
    // A point, or a construction plane or point the hole follows (#8527), found by name.
    let (to, to_ref) = object_param(s, p.get("to"), cmd, "to", "on the face to drill to")?;
    let to = match to.map(|t| t.0) {
        Some(point) if to_ref.is_none() && position_in_component && crate::frames::mapped() => {
            let inverse = solidcraft_doc::mat_inverse(&s.active_component_frame()).ok_or_else(|| bad(cmd, "invalid hole component frame"))?;
            Some(solidcraft_doc::apply_point(&inverse, point))
        }
        // A position picked on a placed body reaches here in that body's frame: the point it
        // drills to, given in the world as the pick was, goes into the same frame.
        Some(point)
            if to_ref.is_none()
                && !position_in_component
                && crate::frames::mapped()
                && let Some(frame) = crate::frames::picked_frame(position) =>
        {
            let inverse = solidcraft_doc::mat_inverse(&frame).ok_or_else(|| bad(cmd, "invalid hole body frame"))?;
            Some(solidcraft_doc::apply_point(&inverse, point))
        }
        other => other,
    };
    let mut p = p.clone();
    let targets = string_list(cmd, &p, "targets")?;
    let target_features = feature_body_refs(s, &p, "target_features", cmd)?;
    // The bodies to drill, as `hole_body` checks them: `participants`, else `targets` (like an
    // extrude's), else `body`, an empty or null `participants` naming none (#36994).
    if string_list(cmd, &p, "participants")?.is_empty() {
        if !targets.is_empty() {
            p["participants"] = json!(targets);
        } else if !target_features.is_empty() {
            // Upstream features alone: the bodies they make are looked up at each rebuild, and no
            // other body is drilled.
        } else if let Some(body) = &body {
            p["participants"] = json!([body]);
        } else if p.get("participants").is_none() {
            if let Some(body) = points.as_ref().filter(|(sp, _, _)| !sp.single).and_then(|(sp, _, _)| sketch_face_body(s, sp.sketch.0)) {
                // Holes at the points of a sketch on a body's face drill that body (#2882): a body
                // further along, past the face, doesn't take them. Stored, so recomputes and
                // reopening keep the same scope.
                p["participants"] = json!([body]);
            } else if (points.is_none() || onto_face)
                && !off_face
                && !position_in_component
                && let Some(body) = body_of_other_component_at(s, position, picked.as_deref())
            {
                // A hole picked on a body of another component (a moved one, shown where it is
                // placed) cuts that body: the pick is already in that body's frame, and the
                // component's own bodies alone would leave nothing to cut.
                p["participants"] = json!([body]);
            } else if let Some(mut shown) = shown_scope_for(s, Operation::Cut) {
                // Like a cut (#3961), a hole leaves hidden bodies alone (#7520): while some are
                // hidden, it drills the shown ones (not a mesh body beside a solid, which a cut
                // that names it is refused for, #33717), stored so showing the others later
                // changes nothing. The body whose face was picked is drilled though hidden (picked
                // through Select Other, or hidden with the dialog open): it is the one the hole
                // is for.
                if !shown.is_empty()
                    && (points.is_none() || onto_face)
                    && !position_in_component
                    && let Some(body) = hidden_body_picked_at(s, position, &shown)
                {
                    shown.push(body);
                }
                if !shown.is_empty() {
                    p["participants"] = json!(shown);
                }
            }
        }
    }
    let reply = add_feature(
        s,
        &p,
        FeatureKind::Hole {
            position: FacePick(position),
            at,
            direction: direction_exprs,
            from_position,
            position_in_component,
            diameter,
            depth,
            hole: kind,
            points: points.map(|x| x.0),
            thread,
            thread_depth,
            hand,
            thread_class,
            modeled,
            ease_out,
            // Never given: a hole made or redefined now sets its modelled thread's wall to the
            // thread's size. Only the format note keeps an older design's as drilled.
            face_as_drawn: false,
            // Never given: a hole made now is cut with continuous flanks.
            half_turn_flanks: false,
            // Never given: a hole made now is drilled at its modelled thread's size.
            drilled_then_sized: false,
            to: to.map(FacePick),
            to_ref,
            references,
            old_surface_start,
            mirror_outward,
            measure_from,
            auto_thread_diameter,
            // Never given: a hole made now is drilled as the command decides. Only the format note
            // marks an older design's drill, and `timeline.redefine` keeps it through an edit that
            // keeps the hole's size and gives that drill.
            saved_drill_for: None,
            hardware,
            far,
            clearance,
            min_wall,
            allowance,
        },
    )?;
    if off_face && measure_from == solidcraft_doc::HoleMeasure::EntryFace && reply.get("note").is_none() {
        return Err(no_face());
    }
    Ok(reply)
}

const MIN_TIP_ANGLE_DEG: f64 = 0.115;

/// Validate a drill tip angle on new input (`solid.hole` and hole edits, #9088).
/// Accepted range is `(0.115°, 180°]`; `180°` produces a flat-bottomed hole.
fn check_hole_tip_angle(s: &Session, angle: &Expr, cmd: &str) -> Result<()> {
    let rad = typed_value(&s.doc, angle, Kind::Angle).map_err(|err| bad(cmd, format!("tip_angle: {err}")))?;
    if !(rad.is_finite() && rad > MIN_TIP_ANGLE_DEG.to_radians() && rad <= std::f64::consts::PI) {
        return Err(bad(
            cmd,
            format!("the drill tip angle must be more than {MIN_TIP_ANGLE_DEG}° and at most 180°, not {}°", (rad.to_degrees() * 1e6).round() / 1e6),
        ));
    }
    Ok(())
}

/// Validate any drill `tip_angle` stored on a `FeatureKind::Hole` (used by `timeline.edit`).
pub(super) fn check_hole_tip_angle_on(s: &Session, kind: &FeatureKind, cmd: &str) -> Result<()> {
    let FeatureKind::Hole { hole, .. } = kind else { return Ok(()) };
    match hole {
        solidcraft_doc::HoleKind::Drilled { tip_angle } => check_hole_tip_angle(s, tip_angle, cmd),
        solidcraft_doc::HoleKind::Counterbore { tip_angle: Some(t), .. } | solidcraft_doc::HoleKind::Countersink { tip_angle: Some(t), .. } => {
            check_hole_tip_angle(s, t, cmd)
        }
        _ => Ok(()),
    }
}

/// A hole's `body` (#36994): the body its position was picked on, and the one it drills when
/// none of `participants`, `targets` and `target_features` names any. A name that no body has, or
/// one that the bodies named, those the `target_features` make among them, leave out, is refused.
fn hole_body(s: &Session, p: &Value, cmd: &str) -> Result<Option<String>> {
    let Some(body) = str_(p, "body").filter(|b| !b.trim().is_empty()) else { return Ok(None) };
    if s.model.state().body(body).is_none() {
        return Err(bad(cmd, format!("`body`: there is no body `{}`", brief(body))));
    }
    let (named, key) = match string_list(cmd, p, "participants")? {
        v if v.is_empty() => (string_list(cmd, p, "targets")?, "targets"),
        v => (v, "participants"),
    };
    let features = feature_body_refs(s, p, "target_features", cmd)?;
    let given = !named.is_empty() || !features.is_empty();
    if given && !named.iter().any(|b| b == "*" || b == body) && !resolved_body_names(s, &[], &features).iter().any(|b| b == body) {
        let key = if named.is_empty() { "target_features" } else { key };
        return Err(bad(cmd, format!("`body` is `{}`, which `{key}` leaves out: name the bodies to drill in `{key}` alone", brief(body))));
    }
    Ok(Some(body.to_string()))
}

/// A hole's seat on its far side, where it comes out of the part (#17908): `far` as
/// `{type: counterbore, cb_diameter, cb_depth}` or `{type: countersink, cs_diameter, cs_angle?}`
/// (90° unless given), or `"same"` for the entry's own counterbore or countersink. None: no far
/// seat.
fn hole_far_seat(s: &Session, cmd: &str, p: &Value, near: &solidcraft_doc::HoleKind) -> Result<Option<solidcraft_doc::HoleSeat>> {
    use solidcraft_doc::{HoleKind, HoleSeat};
    let seat = match p.get("far") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(t)) if t == "same" => match near {
            HoleKind::Counterbore { cb_diameter, cb_depth, .. } => {
                HoleSeat::Counterbore { cb_diameter: cb_diameter.clone(), cb_depth: cb_depth.clone() }
            }
            HoleKind::Countersink { cs_diameter, cs_angle, .. } => {
                HoleSeat::Countersink { cs_diameter: cs_diameter.clone(), cs_angle: cs_angle.clone() }
            }
            _ => return Err(bad(cmd, "`far: \"same\"` needs `type: counterbore` or `type: countersink`")),
        },
        Some(f @ Value::Object(_)) => match f.get("type").and_then(Value::as_str) {
            Some("counterbore") => HoleSeat::Counterbore { cb_diameter: req_expr(cmd, f, "cb_diameter")?, cb_depth: req_expr(cmd, f, "cb_depth")? },
            Some("countersink") => HoleSeat::Countersink {
                cs_diameter: req_expr(cmd, f, "cs_diameter")?,
                cs_angle: match f.get("cs_angle") {
                    None | Some(Value::Null) => "90 deg".into(),
                    Some(_) => req_expr(cmd, f, "cs_angle")?,
                },
            },
            _ => return Err(bad(cmd, "`far.type` must be counterbore or countersink")),
        },
        Some(_) => return Err(bad(cmd, "`far` must be \"same\" or {type: counterbore|countersink, …}")),
    };
    match &seat {
        HoleSeat::Counterbore { cb_diameter, cb_depth } => {
            check_expr(s, cb_diameter, Kind::Length, cmd, "far.cb_diameter")?;
            check_expr(s, cb_depth, Kind::Length, cmd, "far.cb_depth")?;
        }
        HoleSeat::Countersink { cs_diameter, cs_angle } => {
            check_expr(s, cs_diameter, Kind::Length, cmd, "far.cs_diameter")?;
            check_expr(s, cs_angle, Kind::Angle, cmd, "far.cs_angle")?;
        }
    }
    Ok(Some(seat))
}

/// A thread's runout parameter: a length, `standard` (ISO 3508's 2.5 P) or `short` (1.25 P);
/// none or 0: no runout.
fn runout_param(s: &Session, p: &Value, cmd: &str, key: &str) -> Result<Option<solidcraft_doc::ThreadRunout>> {
    Ok(match p.get(key) {
        None | Some(Value::Null) => None,
        Some(Value::String(t)) if t == "standard" => Some(solidcraft_doc::ThreadRunout::Standard),
        Some(Value::String(t)) if t == "short" => Some(solidcraft_doc::ThreadRunout::Short),
        Some(Value::Number(n)) if n.as_f64() == Some(0.0) => None,
        Some(_) => {
            let e = expr(p, key).ok_or_else(|| bad(cmd, format!("`{key}` must be a length, \"standard\" or \"short\"")))?;
            check_expr(s, &e, Kind::Length, cmd, key)?;
            Some(solidcraft_doc::ThreadRunout::Length { length: e })
        }
    })
}

/// Where reference edges (#37) put a hole's (or a cylinder's or a cone's) centre picked at `at` on a flat
/// face, `dir` into it: at their distances from the edges, which must be straight edges at the
/// given points, and cross. A bare distance or offset is in the design's unit, as the feature
/// keeps it ([`in_design_units`]).
fn referenced_centre(s: &Session, cmd: &str, references: &[solidcraft_doc::HoleReference], at: Vec3, dir: Vec3) -> Result<Vec3> {
    let length = |e: &str| built_length(s, &s.doc.with_design_unit(e, Kind::Length)).map_err(|e| bad(cmd, format!("`references`: {e}")));
    let st = s.model.state();
    // A reference circle (#18047): on its centre, moved by the offset.
    if let [r] = references
        && let Some(o) = &r.circle
    {
        let mut offset = [0.0; 2];
        for (v, e) in offset.iter_mut().zip([&o.x, &o.y]) {
            *v = length(e)?;
        }
        let frame = solidcraft_doc::hole_reference::circle_frame(&st, at, dir, (r.edge.0, None), true).map_err(|e| bad(cmd, e.to_string()))?;
        return frame.place(offset).map_err(|e| bad(cmd, e.to_string()));
    }
    let mut distances = Vec::with_capacity(references.len());
    for r in references {
        distances.push(length(&r.distance)?);
    }
    let edges: Vec<(Vec3, Option<&str>)> = references.iter().map(|r| (r.edge.0, None)).collect();
    let frame = solidcraft_doc::hole_reference::reference_frame(&st, at, dir, &edges, true).map_err(|e| bad(cmd, e.to_string()))?;
    let centre = frame.place(at, &distances).map_err(|e| bad(cmd, e.to_string()))?;
    if !solidcraft_doc::hole_reference::on_reference_face(&st, &frame, centre) {
        let what = match cmd {
            "solid.cylinder" => "cylinder's base",
            "solid.cone" => "cone's base",
            _ => "hole's centre",
        };
        return Err(bad(cmd, format!("the reference distances put the {what} off its face")));
    }
    Ok(centre)
}

/// A hole's reference edges (#37): `references: [{edge: [x, y, z], distance: expr}]`, at most
/// two, each distance a length.
fn hole_reference_params(s: &Session, p: &Value, cmd: &str) -> Result<Vec<solidcraft_doc::HoleReference>> {
    let Some(v) = p.get("references") else { return Ok(Vec::new()) };
    let list = v.as_array().ok_or_else(|| bad(cmd, "`references` must be a list of {edge: [x, y, z], distance}"))?;
    let most = solidcraft_doc::hole_reference::MAX_HOLE_REFERENCES;
    if list.len() > most {
        return Err(bad(cmd, format!("a hole takes at most {most} `references`")));
    }
    let mut out = Vec::with_capacity(list.len());
    for (i, r) in list.iter().enumerate() {
        // A reference circle (#18047): `{circle: [x, y, z], offset?: [x, y]}`, the only one.
        if let Some(c) = r.get("circle") {
            let edge = vec3(c).ok_or_else(|| bad(cmd, format!("`references[{i}].circle` must be a point [x, y, z] on a circle or arc edge")))?;
            if list.len() > 1 {
                return Err(bad(cmd, "a reference circle is the only reference: give no other `references` with it"));
            }
            let zero = || Value::from(0);
            let offset = match r.get("offset") {
                None | Some(Value::Null) => [zero(), zero()],
                Some(v) => match v.as_array().map(Vec::as_slice) {
                    Some([x, y]) => [x.clone(), y.clone()],
                    _ => return Err(bad(cmd, format!("`references[{i}].offset` must be [x, y], each a length"))),
                },
            };
            let mut axes = Vec::with_capacity(2);
            for (v, axis) in offset.iter().zip(["x", "y"]) {
                let holder = serde_json::json!({ "v": v });
                let e = expr(&holder, "v").ok_or_else(|| bad(cmd, format!("`references[{i}].offset` {axis} {}", expr_problem(Some(v)))))?;
                check_expr(s, &e, Kind::Length, cmd, "references")?;
                axes.push(e);
            }
            let [x, y]: [solidcraft_doc::Expr; 2] = axes.try_into().map_err(|_| bad(cmd, "`references` offset"))?;
            out.push(solidcraft_doc::HoleReference {
                edge: Position(edge),
                distance: "0".into(),
                circle: Some(solidcraft_doc::CircleOffset { x, y }),
            });
            continue;
        }
        let edge = r
            .get("edge")
            .and_then(vec3)
            .ok_or_else(|| bad(cmd, format!("`references[{i}].edge` must be a point [x, y, z] on a straight edge of the face")))?;
        let distance = expr(r, "distance").ok_or_else(|| bad(cmd, format!("`references[{i}].distance` {}", expr_problem(r.get("distance")))))?;
        check_expr(s, &distance, Kind::Length, cmd, "references")?;
        out.push(solidcraft_doc::HoleReference { edge: Position(edge), distance, circle: None });
    }
    Ok(out)
}

/// The body whose face is nearest `p` (within its pick tolerance), when it belongs to another
/// component than the active one: among the bodies `picked` names, or any body when it is `None`.
fn body_of_other_component_at(s: &Session, p: Vec3, picked: Option<&[String]>) -> Option<String> {
    let st = s.model.state();
    let body = body_with_face_at(&st, p, |b| picked.is_none_or(|names| names.contains(&b.name)))?;
    (s.doc.model_body_component(body) != s.active_component).then(|| body.name.clone())
}

/// The model body under a vertex, face or edge pick (`{vertex|face|edge: p}`), when the running
/// command picked it on the placed model (the first body [`crate::frames::picked`] gives).
fn picked_body(s: &Session, v: &Value) -> Option<String> {
    let p = ["vertex", "face", "edge"].iter().find_map(|k| v.get(*k).and_then(crate::params::vec3))?;
    let under = crate::frames::picked(p)?.into_iter().next()?;
    s.model.state().bodies.iter().find(|b| b.definition_name() == under).map(|b| b.name.clone())
}

/// The bodies of the model a pick at `p` met, when the running command picked it on the placed
/// model (as a face pick reads them, #419); `None` otherwise.
pub(super) fn picked_bodies(s: &Session, p: Vec3) -> Option<Vec<String>> {
    model_bodies_of(s, crate::frames::picked(p)?)
}

/// [`picked_bodies`] for the running command's `nth` pick seen at `p` (counting from 0): two
/// picks on parts placed apart can be one point in their own frames.
pub(super) fn picked_bodies_nth(s: &Session, p: Vec3, nth: usize) -> Option<Vec<String>> {
    model_bodies_of(s, crate::frames::picked_nth(p, nth)?)
}

fn model_bodies_of(s: &Session, names: Vec<String>) -> Option<Vec<String>> {
    let st = s.model.state();
    let bodies: Vec<String> = st.bodies.iter().filter(|b| names.iter().any(|n| n == b.definition_name())).map(|b| b.name.clone()).collect();
    (!bodies.is_empty()).then_some(bodies)
}

/// The hidden body whose face holds `p`, when no shown body has a face there: a face shared by
/// a shown and a hidden body is the shown one's, as a pick in the view would take it (#7520).
fn hidden_body_picked_at(s: &Session, p: Vec3, shown: &[String]) -> Option<String> {
    let st = s.model.state();
    if body_with_face_at(&st, p, |b| shown.contains(&b.name)).is_some() {
        return None;
    }
    let scope: Vec<&str> = active_scope(s, &st).into_iter().map(|b| b.name.as_str()).collect();
    body_with_face_at(&st, p, |b| scope.contains(&b.name.as_str())).map(|b| b.name.clone())
}

/// The body, among those `keep` takes, with the face nearest `p` within its pick tolerance.
fn body_with_face_at(
    st: &solidcraft_doc::ModelState,
    p: Vec3,
    keep: impl Fn(&solidcraft_doc::ModelBody) -> bool,
) -> Option<&solidcraft_doc::ModelBody> {
    st.bodies
        .iter()
        .filter(|b| !b.body.is_mesh() && keep(b))
        .filter_map(|b| {
            let tolerance = solidcraft_doc::appearance::pick_tolerance(b);
            // Its exact box is asked first: it holds every face, and needs no display mesh made.
            if b.body.exact_bounds().is_ok_and(|bounds| out_of_pick_reach(&bounds, p, tolerance)) {
                return None;
            }
            #[cfg(test)]
            body_face_at_tests::count_scan(b);
            let (d, _) = solidcraft_doc::appearance::nearest_face(b, p)?;
            (d <= tolerance).then_some((d, b))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, b)| b)
}

/// Whether no face of a body whose exact box is `bounds` is within `tolerance` of `p`.
///
/// `true` when `p` lies outside the box ([`solidcraft_kernel::Body::exact_bounds`]) grown by
/// the tolerance and a margin. `false` (query the faces) for a point, box or tolerance that
/// is not finite, an empty box and values past 1e60.
///
/// The exact box holds every face, so a body skipped here has no face as near. The margin,
/// 1e-9 of the scale and of the tolerance, covers rounding at the box boundary.
pub(super) fn out_of_pick_reach(bounds: &solidcraft_geom::Aabb3, p: Vec3, tolerance: f64) -> bool {
    const LARGEST: f64 = 1e60;
    if bounds.is_empty() || !tolerance.is_finite() || !p.is_finite() || !bounds.min.is_finite() || !bounds.max.is_finite() {
        return false;
    }
    let scale = [p, bounds.min, bounds.max].iter().fold(0.0_f64, |m, v| m.max(v.x.abs()).max(v.y.abs()).max(v.z.abs()));
    if scale > LARGEST {
        return false;
    }
    let reach = tolerance + (tolerance.abs() + scale) * 1e-9 + 1e-100;
    !bounds.inflated(reach).contains(p)
}

#[cfg(test)]
#[path = "body_face_at_tests.rs"]
mod body_face_at_tests;

/// The points of a sketch a hole drills at when only the sketch is given.
pub fn sketch_hole_points(s: &Session, sketch: u64) -> Vec<String> {
    let st = s.model.state();
    let Some(ss) = st.sketch(sketch) else { return Vec::new() };
    let mut ends: Vec<usize> = Vec::new();
    // An arc's centre (a filleted corner's, say) is geometry of the arc, not a hole site, unless a
    // circle or ellipse is centred there too.
    let closed_centres: Vec<usize> = ss
        .sketch
        .curves
        .iter()
        .filter_map(|c| match &c.kind {
            solidcraft_sketch::CurveKind::Circle { c, .. } | solidcraft_sketch::CurveKind::Ellipse { c, .. } => Some(*c),
            _ => None,
        })
        .collect();
    for c in &ss.sketch.curves {
        match &c.kind {
            solidcraft_sketch::CurveKind::Circle { .. } => {}
            solidcraft_sketch::CurveKind::Arc { c, a, b } => {
                ends.extend([*a, *b]);
                if !closed_centres.contains(c) {
                    ends.push(*c);
                }
            }
            solidcraft_sketch::CurveKind::Line { a, b } => ends.extend([*a, *b]),
            solidcraft_sketch::CurveKind::Ellipse { m, .. } => ends.push(*m),
            solidcraft_sketch::CurveKind::Spline { pts, .. } => ends.extend(pts.iter().copied()),
            solidcraft_sketch::CurveKind::Conic { a, b, apex, .. } => ends.extend([*a, *b, *apex]),
        }
    }
    // A construction rectangle's centre sits at the midpoint of its construction diagonal: it is
    // the rectangle's reference geometry, not a hole site. It counts as that only when the diagonal
    // closes a rectangle: each of its ends has exactly two other lines, the four reach the same two
    // corners, and every line at any of the four corners (the edges and both diagonals) is
    // construction.
    let lines: Vec<(&solidcraft_sketch::Curve, [usize; 2])> = ss
        .sketch
        .curves
        .iter()
        .filter_map(|c| match &c.kind {
            solidcraft_sketch::CurveKind::Line { a, b } => Some((c, [*a, *b])),
            _ => None,
        })
        .collect();
    let at = |v: usize| lines.iter().filter(move |(_, e)| e.contains(&v));
    let construction_rectangle_centre = |l: usize| -> bool {
        let Some(diag) = ss.sketch.curves.get(l) else { return false };
        let solidcraft_sketch::CurveKind::Line { a, b } = &diag.kind else { return false };
        let (a, b) = (*a, *b);
        let far = |v: usize| -> Vec<usize> {
            let mut f: Vec<usize> = at(v).filter(|(_, e)| *e != [a, b] && *e != [b, a]).map(|(_, e)| if e[0] == v { e[1] } else { e[0] }).collect();
            f.sort_unstable();
            f
        };
        let (fa, fb) = (far(a), far(b));
        fa.len() == 2 && fa == fb && !fa.contains(&a) && !fa.contains(&b) && [a, b, fa[0], fa[1]].iter().all(|&v| at(v).all(|(c, _)| c.construction))
    };
    for con in &ss.sketch.constraints {
        if let solidcraft_sketch::ConstraintKind::Midpoint { p, l } = &con.kind
            && construction_rectangle_centre(*l)
        {
            ends.push(*p);
        }
    }
    // A circular pattern's centre (whether made for the pattern, a lone guide point, or a
    // construction or projected circle's or ellipse's centre) is rotation reference geometry, not
    // a hole site, unless an authored regular circle or ellipse is centred there or the point is
    // itself patterned as a standalone point.
    let mut circular_centres: Vec<usize> = ss
        .sketch
        .patterns
        .iter()
        .filter_map(|pat| match &pat.kind {
            solidcraft_sketch::SketchPatternKind::Circular { center, .. } => ss.sketch.resolve_point(center),
            solidcraft_sketch::SketchPatternKind::Rectangular { .. } => None,
        })
        .chain(ss.sketch.constraints.iter().filter_map(|con| match &con.kind {
            solidcraft_sketch::ConstraintKind::PatternPoint { center: Some(c), .. } => Some(*c),
            _ => None,
        }))
        .collect();
    circular_centres.sort_unstable();
    circular_centres.dedup();
    let regular_closed_at = |pt: usize| {
        ss.sketch.curves.iter().any(|cu| {
            !cu.construction
                && cu.link.is_none()
                && matches!(
                    &cu.kind,
                    solidcraft_sketch::CurveKind::Circle { c: cc, .. } | solidcraft_sketch::CurveKind::Ellipse { c: cc, .. } if *cc == pt
                )
        })
    };
    let construction_closed_at = |pt: usize| {
        ss.sketch.curves.iter().any(|cu| {
            cu.construction
                && matches!(
                    &cu.kind,
                    solidcraft_sketch::CurveKind::Circle { c: cc, .. } | solidcraft_sketch::CurveKind::Ellipse { c: cc, .. } if *cc == pt
                )
        })
    };
    let patterned_point =
        |c: usize| {
            ss.sketch.patterns.iter().any(|pat| {
                let seeds: Vec<usize> =
                    pat.entities.iter().filter(|id| ss.sketch.curve_index(id).is_none()).filter_map(|id| ss.sketch.resolve_point(id)).collect();
                seeds.contains(&c)
                    || pat.instances.iter().flat_map(|inst| &inst.points).any(|(seed, copy)| {
                        ss.sketch.resolve_point(copy) == Some(c) && ss.sketch.resolve_point(seed).is_some_and(|s| seeds.contains(&s))
                    })
            }) || ss.sketch.constraints.iter().any(|con| {
                matches!(&con.kind, solidcraft_sketch::ConstraintKind::PatternPoint { p, q, .. }
                if (*p == c || *q == c) && !ss.sketch.curves.iter().any(|cu| cu.kind.uses(*p)))
            })
        };
    for c in circular_centres {
        if !ends.contains(&c) && !regular_closed_at(c) && !patterned_point(c) {
            ends.push(c);
        }
        if let Some(pc) = ss.sketch.point(c) {
            for (i, p) in ss.sketch.points.iter().enumerate() {
                if solidcraft_kernel::curves::ordered_nearby_points(&[p.pos], &[pc], 1e-6, 16).unwrap_or(false)
                    && (p.link.is_some() || construction_closed_at(i))
                    && !ends.contains(&i)
                    && !regular_closed_at(i)
                    && !patterned_point(i)
                {
                    ends.push(i);
                }
            }
        }
    }
    // A point marked construction (#18448) is reference geometry too.
    ss.sketch.points.iter().enumerate().filter(|(i, p)| p.id != "origin" && !p.construction && !ends.contains(i)).map(|(_, p)| p.id.clone()).collect()
}

pub(super) fn face_points(s: &Session, p: &Value, cmd: &str) -> Result<Vec<Vec3>> {
    let a = p.get("faces").and_then(Value::as_array).ok_or_else(|| bad(cmd, "`faces` must be a list of points or face names"))?;
    if a.is_empty() || a.len() > crate::schema::MAX_FACE_PICKS {
        return Err(bad(cmd, crate::schema::face_count_message(a.len())));
    }
    a.iter().map(|v| super::face::face_ref(s, v, str_(p, "body"), cmd)).collect()
}

/// The body the `faces` picks of `p` apply to: see [`super::face::faces_body`].
pub(super) fn faces_body(s: &Session, p: &Value, faces: &[Vec3]) -> super::face::FacesBody {
    let refs = p.get("faces").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    super::face::faces_body(s, p, refs, faces)
}

/// [`add_feature`] for a feature on picked faces: its result warns when a pick was shared by
/// bodies touching flush ([`super::face::FacesBody::warn`]), and a refusal that lost the face
/// because of that says so ([`super::face::FacesBody::explain`]).
pub(super) fn add_face_feature(picked: &super::face::FacesBody, s: &mut Session, p: &Value, kind: FeatureKind) -> Result<Value> {
    picked.refuse_hidden(&kind)?;
    match add_feature(s, p, kind) {
        Ok(out) => Ok(picked.warn(out)),
        Err(e) => Err(picked.explain(s, e)),
    }
}

fn shell(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.shell";
    // No face opened: a closed hollow body, its void sealed inside.
    let faces = match p.get("faces").and_then(Value::as_array) {
        Some(a) if a.is_empty() => Vec::new(),
        _ => face_points(s, p, cmd)?,
    };
    let picked = faces_body(s, p, &faces);
    let thickness = req_expr(cmd, p, "thickness")?;
    check_expr(s, &thickness, Kind::Length, cmd, "thickness")?;
    let direction = str_(p, "direction").map(str::to_ascii_lowercase).unwrap_or_default();
    if !matches!(direction.as_str(), "" | "inside" | "outside" | "both") {
        return Err(bad(cmd, "`direction` must be inside, outside or both"));
    }
    add_face_feature(
        &picked,
        s,
        p,
        FeatureKind::Shell {
            faces: faces.into_iter().map(FacePick).collect(),
            thickness,
            body: picked.body.clone().map(BodyName),
            direction: if direction == "inside" { String::new() } else { direction },
            tangent_chain: bool_(p, "tangent_chain").unwrap_or(false),
        },
    )
}

fn draft(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.draft";
    let faces = face_points(s, p, cmd)?;
    let picked = faces_body(s, p, &faces);
    let tangent = match p.get("tangent") {
        None => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`tangent` must be true or false"))?,
    };
    let angle = req_expr(cmd, p, "angle")?;
    let radians = s.doc.eval(&angle, Kind::Angle).map_err(|e| bad(cmd, format!("angle: {e}")))?;
    let neutral = plane_param_named(s, p.get("neutral"), cmd, "neutral")?;
    let vals = s.doc.evaluation_values();
    let pl = s.doc.resolve_plane_in(&vals, &neutral, 0, s.active_component, Some(&s.model.state()))?;
    let pull = match p.get("pull") {
        Some(v) if tangent && !v.is_null() => direction3(v).ok_or_else(|| bad(cmd, "`pull` must be a nonzero direction"))?,
        v => v.and_then(direction3).unwrap_or_else(|| pl.normal()),
    };
    if tangent {
        cad_geom::tangent_draft::direction(&pl, pull, radians).map_err(|why| bad(cmd, format!("invalid tangent draft `angle` or `pull`: {why}")))?;
    }
    add_face_feature(
        &picked,
        s,
        p,
        FeatureKind::Draft {
            faces: faces.into_iter().map(FacePick).collect(),
            angle,
            neutral,
            pull: Dir(pull),
            tangent,
            body: picked.body.clone().map(BodyName),
        },
    )
}

pub(super) fn sketch_id(s: &Session, v: Option<&Value>, cmd: &str, what: &str) -> Result<u64> {
    let key = sketch_key(v).ok_or_else(|| bad(cmd, format!("`{what}` must be a sketch id or name")))?;
    match find_sketch(s, &key, cmd)? {
        Some(f) => Ok(f.id),
        None => Err(bad(cmd, format!("no sketch `{key}`"))),
    }
}

/// The sketch `key` names: a sketch's id first, as sketch lookups always read one, then a name by
/// the one rule every name lookup follows (#11258, #28953). The active component's own sketch
/// wins, and a name several sketches share there is refused with their ids, never read as the
/// first of them. `Ok(None)`: no sketch has that id or name.
pub(crate) fn find_sketch<'a>(s: &'a Session, key: &str, cmd: &str) -> Result<Option<&'a solidcraft_doc::Feature>> {
    let is_sketch = |f: &solidcraft_doc::Feature| matches!(f.kind, FeatureKind::Sketch { .. });
    if let Some(f) = key.parse::<u64>().ok().and_then(|id| s.doc.feature(id)).filter(|f| is_sketch(f)) {
        return Ok(Some(f));
    }
    s.doc.find_one_feature_in(key, Some(s.active_component), is_sketch).map_err(|ids| {
        let ids = ids.iter().map(u64::to_string).collect::<Vec<_>>().join(", ");
        bad(cmd, format!("several sketches are called `{key}` (ids {ids}): give the sketch's id"))
    })
}

/// [`find_sketch`], else the feature `key` names when it is no sketch, so the caller can say so.
pub(crate) fn sketch_or_feature<'a>(s: &'a Session, key: &str, cmd: &str) -> Result<Option<&'a solidcraft_doc::Feature>> {
    Ok(find_sketch(s, key, cmd)?.or_else(|| s.doc.find_feature(key)))
}

/// The key [`sketch_id`] and [`feature_sketch`] look a sketch up by: an id (a number) or a name.
pub(crate) fn sketch_key(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(Value::String(x)) => Some(x.clone()),
        _ => None,
    }
}

fn sweep(s: &mut Session, p: &Value) -> Result<Value> {
    super::extrude_component::construct(s, p, "solid.sweep", sweep_body)
}

/// The sweep `p` asks for, in the active component.
fn sweep_body(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.sweep";
    // A body's edges picked as pieces of a rail come in as linked curves of a 3D sketch (#15267).
    let given = super::edge_rail::included(s, p, cmd)?;
    let p = &*given;
    let face = p.get("face").filter(|v| !v.is_null());
    if face.is_some() && (p.get("sketch").is_some_and(|v| !v.is_null()) || p.get("profiles").is_some()) {
        return Err(bad(cmd, "a sweep's profile is either a face or a sketch, not both"));
    }
    // A planar body face sweeps like a profile (its edges projected into a sketch on it).
    let (sketch, face_profile, face_body) = match face {
        Some(fp) => {
            let fp = vec3(fp).ok_or_else(|| bad(cmd, "`face` must be a point [x, y, z] on the face"))?;
            let (id, inside, body) = super::face::sketch_of_face(s, fp, cmd, str_(p, "face_body"), fixed_param(p, cmd)?)?;
            s.active_sketch = None;
            s.sketching_view = None;
            (id, Some(ProfileSel::Points { points: vec![inside] }), Some(body))
        }
        None => (feature_sketch(s, p, cmd)?, None, None),
    };
    let (path_sketch, path, path_body, path_edges) = sweep_path(s, p, cmd)?;
    let (orientation, twist, scale) = sweep_options(s, p, cmd)?;
    let (rails, rail_fit) = sweep_rails(s, p, cmd, path_body.is_none().then_some(path_sketch))?;
    let operation = operation(p, cmd)?;
    let target_features = feature_body_refs(s, p, "target_features", cmd)?;
    let mut targets = face_join_targets(s, p, operation, &[sketch], cmd)?;
    // A sweep from a face joins the body the face is on, as a revolve's does (#2747).
    if targets.is_empty()
        && target_features.is_empty()
        && operation == Operation::Join
        && !all_bodies_touched(p, cmd)?
        && string_list(cmd, p, "participants")?.is_empty()
    {
        targets.extend(face_body.clone().map(BodyName));
    }
    let profiles = match face_profile {
        Some(f) => f,
        None => profiles_or_default(s, p, sketch, cmd)?,
    };
    let whole_curves = match p.get("whole_curves") {
        None | Some(Value::Null) => true,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`whole_curves` must be true or false"))?,
    };
    let mut kind = FeatureKind::Sweep {
        sketch: SketchId(sketch),
        profiles,
        path_sketch: SketchId(path_sketch),
        path,
        path_body,
        path_edges,
        orientation,
        twist,
        scale,
        rails,
        rail_fit,
        operation,
        targets,
        target_features,
        whole_curves,
    };
    // The path's points on a body's edges and the direction the profile follows are given in the
    // world: they go into the active component's frame, as `frames` maps the face pick.
    super::component::to_active_frame_geometry(s, &mut kind);
    add_feature_in(s, p, kind, false)
}

/// A sweep's path (#2216, #16168): a chain of a body's edges (`path_body` and `path_edges`) or
/// a chain of sketch curves (`path_sketch` and `path`, whose entries may name the sketch each
/// curve is in). The body's edges are a point on each edge of the chain; the path runs from the
/// end nearest the profile.
pub(super) fn sweep_path(s: &Session, p: &Value, cmd: &str) -> Result<(u64, Vec<solidcraft_doc::PathEntry>, Option<BodyName>, Vec<Position>)> {
    if p.get("path_body").is_some_and(|b| !b.is_null()) {
        let body = str_(p, "path_body").ok_or_else(|| bad(cmd, "`path_body` must be a body name"))?;
        if s.model.state().body(body).is_none() {
            return Err(bad(cmd, format!("no body `{body}`")));
        }
        let edges = path_edge_points(p, cmd)?;
        return Ok((0, Vec::new(), Some(BodyName::from(body)), edges));
    }
    let path_sketch = sketch_id(s, p.get("path_sketch"), cmd, "path_sketch")?;
    // A bare string was and is one curve of the path's sketch (`string_list` accepted it).
    let path_value = p.get("path").ok_or_else(|| bad(cmd, "`path` must list curve ids"))?;
    let path: Vec<Value> = match path_value {
        Value::String(_) => vec![path_value.clone()],
        Value::Array(a) => a.clone(),
        _ => return Err(bad(cmd, "`path` must list curve ids")),
    };
    if path.is_empty() || path.len() > 1000 {
        return Err(bad(cmd, "the path needs 1…1000 curves"));
    }
    // A curve of the path's sketch is its id; a curve of another sketch is saved with that
    // sketch, so a path may join the curves of several sketches (#16168).
    let path = path
        .iter()
        .map(|e| match e {
            Value::String(id) => Ok(solidcraft_doc::PathEntry::OfPathSketch(id.clone())),
            Value::Object(o) => {
                let curve =
                    o.get("curve").and_then(Value::as_str).ok_or_else(|| bad(cmd, "each `path` entry must be a curve id or {sketch, curve}"))?;
                let sketch = sketch_id(s, o.get("sketch"), cmd, "path curve's sketch")?;
                Ok(solidcraft_doc::PathEntry::OfSketch { sketch: solidcraft_doc::SketchId(sketch), curve: curve.to_string() })
            }
            _ => Err(bad(cmd, "each `path` entry must be a curve id or {sketch, curve}")),
        })
        .collect::<Result<Vec<_>>>()?;
    Ok((path_sketch, path, None, Vec::new()))
}

/// [`sweep_path`] for a feature whose path is curves of its path sketch only (Pipe, Pattern
/// on Path): each entry as its curve id. A curve of another sketch is refused.
pub(super) fn one_sketch_path(s: &Session, p: &Value, cmd: &str) -> Result<(u64, Vec<String>, Option<BodyName>, Vec<Position>)> {
    let (path_sketch, path, path_body, path_edges) = sweep_path(s, p, cmd)?;
    let path = path
        .into_iter()
        .map(|e| match e {
            solidcraft_doc::PathEntry::OfPathSketch(id) => Ok(id),
            solidcraft_doc::PathEntry::OfSketch { sketch, curve } if sketch.0 == path_sketch => Ok(curve),
            solidcraft_doc::PathEntry::OfSketch { .. } => Err(bad(cmd, "the path's curves must all be in `path_sketch`")),
        })
        .collect::<Result<Vec<_>>>()?;
    Ok((path_sketch, path, path_body, path_edges))
}

/// The points on the edges of a sweep's path (`path_edges`), one on each edge of the chain.
fn path_edge_points(p: &Value, cmd: &str) -> Result<Vec<Position>> {
    let a = p.get("path_edges").and_then(Value::as_array).ok_or_else(|| bad(cmd, "`path_edges` must be a list of points"))?;
    if a.is_empty() || a.len() > 1000 {
        return Err(bad(cmd, "the path needs 1…1000 edges"));
    }
    a.iter().map(|e| vec3(e).map(Position::from).ok_or_else(|| bad(cmd, "each `path_edges` entry must be a point [x,y,z]"))).collect()
}

/// A sweep's `orientation`, `twist` and `scale` (solid.sweep and surface.sweep), checked: an
/// orientation the sweep knows, a twist within 50 turns, an end scale within 0.01…100.
pub(super) fn sweep_options(s: &Session, p: &Value, cmd: &str) -> Result<(SweepOrientation, Option<Expr>, Option<Expr>)> {
    let orientation = match p.get("orientation") {
        None | Some(Value::Null) => SweepOrientation::Perpendicular,
        Some(v) => sweep_orientation(v).map_err(|e| bad(cmd, e))?,
    };
    if let Some(on) = orientation.faces() {
        if s.model.state().body(&on.body.0).is_none() {
            return Err(bad(cmd, format!("no body `{}`", on.body)));
        }
        if let Some(angle) = &on.angle {
            let v = typed_value(&s.doc, angle, Kind::Angle).map_err(|e| bad(cmd, format!("the `orientation`'s angle: {e}")))?;
            if !(v.is_finite() && v.abs() <= solidcraft_kernel::SweepOptions::MAX_LEAN) {
                return Err(bad(cmd, "the `orientation`'s `angle` must be within one turn (360 deg)"));
            }
        }
    }
    let twist = match p.get("twist") {
        None | Some(Value::Null) => None,
        Some(_) => {
            let t = expr(p, "twist").ok_or_else(|| bad(cmd, "`twist` must be an angle or an expression"))?;
            let v = typed_value(&s.doc, &t, Kind::Angle).map_err(|e| bad(cmd, format!("twist: {e}")))?;
            if !(v.is_finite() && v.abs() <= solidcraft_kernel::SweepOptions::MAX_TWIST) {
                return Err(bad(cmd, "`twist` must be within 50 turns (18000 deg)"));
            }
            Some(t)
        }
    };
    let scale = match p.get("scale") {
        None | Some(Value::Null) => None,
        Some(_) => {
            let k = req_expr(cmd, p, "scale")?;
            let v = typed_value(&s.doc, &k, Kind::Unitless).map_err(|e| bad(cmd, format!("scale: {e}")))?;
            let range = solidcraft_kernel::SweepOptions::MIN_SCALE..=solidcraft_kernel::SweepOptions::MAX_SCALE;
            if !(v.is_finite() && range.contains(&v)) {
                return Err(bad(cmd, "`scale` (the end scale) must be between 0.01 and 100"));
            }
            Some(k)
        }
    };
    Ok((orientation, twist, scale))
}

/// A sweep's `orientation` as given (not `null`): perpendicular or parallel (any case), a
/// non-zero direction `[x, y, z]`, `{x, y, z}` or `{direction: …}`, or the faces the path lies on
/// ([`faces_orientation`]). The error is the message.
#[doc(hidden)]
pub fn sweep_orientation(v: &Value) -> std::result::Result<SweepOrientation, &'static str> {
    match v {
        Value::String(o) if o.eq_ignore_ascii_case("perpendicular") => Ok(SweepOrientation::Perpendicular),
        Value::String(o) if o.eq_ignore_ascii_case("parallel") => Ok(SweepOrientation::Parallel),
        Value::Object(o) if o.contains_key("faces") => faces_orientation(o),
        v => {
            let d = direction3(v)
                .or_else(|| v.get("direction").and_then(direction3))
                .ok_or("`orientation` must be perpendicular, parallel, a direction [x, y, z] or {faces, body}")?;
            if !(d.len() > 1e-9) {
                return Err("the `orientation` direction must not be zero");
            }
            Ok(SweepOrientation::Direction(Dir(d)))
        }
    }
}

/// The faces a sweep's path lies on, as its `orientation`: `{faces: [points], body, angle?}`, or
/// the same under `faces`, as a design saves it.
fn faces_orientation(o: &serde_json::Map<String, Value>) -> std::result::Result<SweepOrientation, &'static str> {
    let o = o.get("faces").and_then(Value::as_object).unwrap_or(o);
    let picks = o.get("faces").and_then(Value::as_array).ok_or("the `orientation`'s `faces` must list points on the faces the path lies on")?;
    if picks.is_empty() || picks.len() > 1000 {
        return Err("the `orientation` needs 1…1000 `faces`");
    }
    let faces = picks.iter().map(|p| vec3(p).map(solidcraft_doc::FacePick)).collect::<Option<Vec<_>>>();
    let faces = faces.ok_or("each of the `orientation`'s `faces` must be a point [x, y, z] on a face")?;
    let body = o.get("body").and_then(Value::as_str).filter(|b| !b.is_empty()).ok_or("the `orientation`'s `faces` need their `body`, by name")?;
    let angle = match o.get("angle") {
        None | Some(Value::Null) => None,
        Some(v) => Some(crate::params::expr(&json!({ "angle": v }), "angle").ok_or("the `orientation`'s `angle` must be an angle or an expression")?),
    };
    Ok(SweepOrientation::Faces(solidcraft_doc::SweepFaces { body: BodyName::from(body), faces, angle }))
}

/// A sweep's guide `rails` and `rail_fit` (solid.sweep and surface.sweep), checked: one or two
/// rails, each a sketch (default: the path's, when the path is a sketch's) and 1…1000 of its
/// curves; a fit of scale or stretch; and no orientation, twist or scale besides, since the
/// rails set those.
pub(super) fn sweep_rails(s: &Session, p: &Value, cmd: &str, path_sketch: Option<u64>) -> Result<(Vec<SweepRail>, RailFit)> {
    let (rails, rail_fit) = guide_rails(s, p, cmd, "sweep", path_sketch)?;
    if !rails.is_empty() {
        for key in ["orientation", "twist", "scale"] {
            if p.get(key).is_some_and(|v| !v.is_null()) {
                return Err(bad(cmd, format!("guide rails set the profile's turn and size along the path: leave out `{key}`")));
            }
        }
    }
    Ok((rails, rail_fit))
}

/// A sweep's or a loft's (`what`) `rails` (a sweep's one or two, a loft's 1…16 `{sketch?, curves}`, each rail's sketch
/// `default_sketch` when it names none) and `rail_fit` (scale | stretch). A rail's curve is an id
/// of the rail's sketch, or `{sketch, curve}` for a piece drawn in another sketch (#15267).
pub(super) fn guide_rails(s: &Session, p: &Value, cmd: &str, what: &str, default_sketch: Option<u64>) -> Result<(Vec<SweepRail>, RailFit)> {
    let rail_fit = match p.get("rail_fit") {
        None | Some(Value::Null) => RailFit::Scale,
        Some(v) => rail_fit_form(v).map_err(|e| bad(cmd, e))?,
    };
    let given = match p.get("rails") {
        None | Some(Value::Null) => return Ok((Vec::new(), rail_fit)),
        Some(Value::Array(a)) => a,
        Some(_) => return Err(bad(cmd, "`rails` must list guide rails: [{sketch, curves: [ids]}]")),
    };
    if what == "loft" {
        let most = solidcraft_kernel::MAX_LOFT_RAILS;
        if !(1..=most).contains(&given.len()) {
            return Err(bad(cmd, format!("a loft takes 1…{most} guide rails")));
        }
    } else if !(1..=2).contains(&given.len()) {
        return Err(bad(cmd, format!("a {what} takes one or two guide rails")));
    }
    let mut rails = Vec::with_capacity(given.len());
    for rail in given {
        let sketch = match (rail.get("sketch").filter(|v| !v.is_null()), default_sketch) {
            (None, Some(sketch)) => sketch,
            (None, None) => return Err(bad(cmd, "each rail needs the `sketch` its curves are in")),
            (Some(_), _) => sketch_id(s, rail.get("sketch"), cmd, "rails[].sketch")?,
        };
        let curves = rail_curves_form(cmd, rail)?
            .into_iter()
            .map(|(of, curve)| match of {
                None => Ok(solidcraft_doc::PathEntry::OfPathSketch(curve)),
                Some(of) => match sketch_id(s, Some(of), cmd, "rails[].curves[].sketch")? {
                    other if other == sketch => Ok(solidcraft_doc::PathEntry::OfPathSketch(curve)),
                    other => Ok(solidcraft_doc::PathEntry::OfSketch { sketch: SketchId(other), curve }),
                },
            })
            .collect::<Result<Vec<_>>>()?;
        rails.push(SweepRail { sketch: SketchId(sketch), curves });
    }
    Ok((rails, rail_fit))
}

/// One rail's `curves` as given, before a sketch is looked up: 1…1000 curves in order, each its
/// id and, for a curve of another sketch (`{sketch, curve}`, #15267), that sketch as given.
pub(crate) fn rail_curves_form<'a>(cmd: &str, rail: &'a Value) -> Result<Vec<(Option<&'a Value>, String)>> {
    let curves: Vec<(Option<&Value>, String)> = match rail.get("curves") {
        Some(Value::Array(pieces)) if pieces.iter().any(Value::is_object) => pieces
            .iter()
            .map(|piece| match piece {
                Value::String(id) => Ok((None, id.clone())),
                Value::Object(o) => match (o.get("curve").and_then(Value::as_str), o.get("sketch")) {
                    (Some(curve), sketch) if sketch_key(sketch).is_some() => Ok((sketch, curve.to_string())),
                    (Some(_), _) => Err(bad(cmd, "`rails[].curves[].sketch` must be a sketch id or name")),
                    (None, _) => Err(bad(cmd, "each rail curve must be a curve id or {sketch, curve}")),
                },
                _ => Err(bad(cmd, "each rail curve must be a curve id or {sketch, curve}")),
            })
            .collect::<Result<_>>()?,
        _ => string_list(cmd, rail, "curves")?.into_iter().map(|id| (None, id)).collect(),
    };
    if curves.is_empty() || curves.len() > 1000 {
        return Err(bad(cmd, "each rail's `curves` must list 1…1000 curve ids in order"));
    }
    Ok(curves)
}

/// Guide rails' `rail_fit` as given (not `null`): scale or stretch, in any case. The error is
/// the message.
pub(crate) fn rail_fit_form(v: &Value) -> std::result::Result<RailFit, &'static str> {
    match v {
        Value::String(f) if f.eq_ignore_ascii_case("scale") => Ok(RailFit::Scale),
        Value::String(f) if f.eq_ignore_ascii_case("stretch") => Ok(RailFit::Stretch),
        _ => Err("`rail_fit` must be scale or stretch"),
    }
}

/// The most connectors a loft takes (#16528).
pub(crate) const MAX_LOFT_CONNECTORS: usize = 64;

/// A loft's `connectors` as given (not `null`; #16528), checked as far as they can be without the
/// design: a list of at most [`MAX_LOFT_CONNECTORS`], each a list of 2…50 points (one a section,
/// in order) `{curve: id, at}`, `at` a number from 0 to 1. The error is the
/// message without the command's name.
pub(crate) fn loft_connectors_form(v: &Value) -> std::result::Result<Vec<LoftConnector>, String> {
    let list = v.as_array().ok_or("`connectors` must be a list of connectors, each a list of points {curve, at}, one on each section in order")?;
    if list.len() > MAX_LOFT_CONNECTORS {
        return Err(format!("a loft takes at most {MAX_LOFT_CONNECTORS} `connectors`"));
    }
    list.iter()
        .enumerate()
        .map(|(c, points)| {
            let points = points
                .as_array()
                .filter(|a| (2..=50).contains(&a.len()))
                .ok_or_else(|| format!("`connectors[{c}]` must list 2…50 points, one on each section in order"))?;
            let points = points
                .iter()
                .enumerate()
                .map(|(s, point)| loft_connector_point(point).map_err(|why| format!("`connectors[{c}][{s}]` {why}")))
                .collect::<std::result::Result<Vec<_>, String>>()?;
            Ok(LoftConnector { points, nearest: false })
        })
        .collect()
}

/// One point of a loft connector as given. The error says what is wrong with it.
fn loft_connector_point(v: &Value) -> std::result::Result<LoftConnectorPoint, &'static str> {
    let o = v.as_object().ok_or("must be {curve: id, at: 0…1}")?;
    if o.keys().any(|k| !matches!(k.as_str(), "curve" | "at")) {
        return Err("takes only `curve` and `at` (a section picked from a body's edges takes no connector yet)");
    }
    let at = o.get("at").and_then(Value::as_f64).filter(|x| x.is_finite() && (0.0..=1.0).contains(x)).ok_or("needs `at`: a number from 0 to 1")?;
    let curve = match o.get("curve") {
        Some(Value::String(id)) if !id.is_empty() && id.len() <= 256 => id.clone(),
        _ => return Err("needs `curve`: the id of a curve of the section's sketch"),
    };
    Ok(LoftConnectorPoint { curve, at })
}

/// A loft's `leave` as given (not `null`; #16528): two entries, the first section's and the
/// last's, each `null` or `{angle?, strength?}` (degrees within 85 either way, default 0; above 0
/// and below 3, default 1). Angle 0 and strength 1 is no value, as a loft without it saves. The
/// error is the message without the command's name.
pub(crate) fn loft_leave_form(v: &Value) -> std::result::Result<[Option<LoftEndLeave>; 2], String> {
    let list = v
        .as_array()
        .filter(|a| a.len() == 2)
        .ok_or("`leave` must be two entries, the first section's and the last's, each null or {angle, strength}")?;
    let one = |end: usize| -> std::result::Result<Option<LoftEndLeave>, String> {
        let name = if end == 0 { "first" } else { "last" };
        match list.get(end) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Object(o)) => {
                if o.keys().any(|k| k != "angle" && k != "strength") {
                    return Err(format!("the {name} `leave` entry takes only `angle` and `strength`"));
                }
                let number = |key: &str, default: f64| match o.get(key) {
                    None | Some(Value::Null) => Some(default),
                    Some(x) => x.as_f64(),
                };
                let angle = number("angle", 0.0)
                    .filter(|a| a.is_finite() && a.abs() <= 85.0)
                    .ok_or_else(|| format!("the {name} section's `angle` must be a number of degrees within 85 either way"))?;
                let strength = number("strength", 1.0)
                    .filter(|x| x.is_finite() && *x > 0.0 && *x < 3.0)
                    .ok_or_else(|| format!("the {name} section's `strength` must be a number above 0 and below 3"))?;
                Ok((angle != 0.0 || strength != 1.0).then_some(LoftEndLeave { angle, strength }))
            }
            Some(_) => Err(format!("the {name} `leave` entry must be null or {{angle, strength}}")),
        }
    };
    Ok([one(0)?, one(1)?])
}

/// A loft's `continuity` (#20545): one word for each end, the first section's first, `g0` to
/// `g3` in solidcore (`Construction::LoftEnds`); both `g0` without it. `null` is refused, as Surface Loft always
/// refused it.
pub(crate) fn loft_continuity_param(p: &Value, cmd: &str) -> Result<[solidcraft_kernel::Continuity; 2]> {
    use solidcraft_kernel::{Construction, Continuity};
    match p.get("continuity") {
        None => Ok([Continuity::G0, Continuity::G0]),
        Some(v) => {
            let list = v.as_array().filter(|a| a.len() == 2).ok_or_else(|| bad(cmd, "`continuity` must be two words, one per end"))?;
            let word = |x: Option<&Value>| crate::params::continuity(cmd, x, "a `continuity` entry", Construction::LoftEnds);
            Ok([word(list.first())?, word(list.get(1))?])
        }
    }
}

/// A loft's `connectors` and `leave` (#16528), checked against its `count` sections.
pub(crate) fn loft_shape_params(p: &Value, cmd: &str, count: usize) -> Result<(Vec<LoftConnector>, [Option<LoftEndLeave>; 2])> {
    let connectors = match p.get("connectors") {
        None | Some(Value::Null) => Vec::new(),
        Some(v) => loft_connectors_form(v).map_err(|e| bad(cmd, e))?,
    };
    if let Some((c, k)) = connectors.iter().enumerate().find(|(_, k)| k.points.len() != count) {
        return Err(bad(cmd, format!("`connectors[{c}]` has {} points: it needs one on each of the {count} sections, in order", k.points.len())));
    }
    let leave = match p.get("leave") {
        None | Some(Value::Null) => [None, None],
        Some(v) => loft_leave_form(v).map_err(|e| bad(cmd, e))?,
    };
    Ok((connectors, leave))
}

/// What the app draws to edit a loft's shape (#16528, [`solidcraft_doc::loft_handles`]): for the
/// loft `command` (`solid.loft` or `surface.loft`) would make with `params`, worked out on a
/// scratch copy of the session, so a dialog's preview and an existing feature's parameters both
/// give it. With `edited`, the loft those parameters redefine, it is spaced as that one stays
/// ([`super::edit::keep_loft_spacing`]), the connectors they leave as they were are taken as the
/// edit takes them, and a surface loft keeps whether it builds construction curves when the
/// parameters leave that out ([`super::edit::keep_edited_omit_construction`]). Nothing in `s` changes.
pub(crate) fn loft_handles(
    s: &Session,
    command: &str,
    params: &Value,
    edited: Option<&str>,
    at: Option<&solidcraft_doc::LoftHandleAt>,
) -> Result<solidcraft_doc::LoftHandles> {
    let mut scratch = s.scratch();
    let mut kind = match command {
        "solid.loft" => loft_kind(&mut scratch, params)?,
        "surface.loft" => super::surface::surface_loft_kind(&mut scratch, params)?,
        _ => return Err(EngineError::Other("loft handles are for solid.loft or surface.loft".into())),
    };
    if let Some(old) = edited.and_then(|name| s.doc.find_feature(name)) {
        super::edit::keep_loft_spacing(&old.kind, &mut kind);
        super::edit::keep_connectors_nearest_for_the_same_points(&old.kind, &mut kind);
        super::edit::keep_edited_omit_construction(&old.kind, params, &mut kind);
    }
    // A section given as a body face is a sketch the copy made: evaluate it.
    scratch.refresh();
    let st = scratch.model.state();
    let component = scratch.active_component;
    let handles = solidcraft_doc::loft_handles(&scratch.doc, &st, &kind, component, at)?;
    Ok(handles.placed(&shown_frame(&scratch, component)))
}

/// [`loft_handles`] of the existing loft or surface loft named `feature`, as it is stored.
pub(crate) fn loft_handles_of(s: &Session, feature: &str, at: Option<&solidcraft_doc::LoftHandleAt>) -> Result<solidcraft_doc::LoftHandles> {
    let f = s.doc.find_feature(feature).ok_or_else(|| EngineError::Other(format!("no feature `{feature}`")))?;
    let st = s.model.state();
    let handles = solidcraft_doc::loft_handles(&s.doc, &st, &f.kind, f.component, at)?;
    Ok(handles.placed(&shown_frame(s, f.component)))
}

/// Where the viewport shows the frame of `component`: the placement the active component is
/// worked on at, else the component's own placement in the document as shown (uncaptured moves
/// and previewed poses included), as a mirror reads a named plane's frame.
pub(super) fn shown_frame(s: &Session, component: u64) -> solidcraft_doc::Mat {
    if component == s.active_component { s.active_component_frame() } else { s.placed_document().component_transform(component) }
}

/// A point section's `tip` as given (not `null`): pointed or tangent, in any case. The error is
/// the message without the command's name.
pub(crate) fn loft_tip_form(v: &Value) -> std::result::Result<LoftTip, &'static str> {
    match v {
        Value::String(t) if t.eq_ignore_ascii_case("pointed") => Ok(LoftTip::Pointed),
        Value::String(t) if t.eq_ignore_ascii_case("tangent") => Ok(LoftTip::Tangent),
        _ => Err("`sections[].tip` must be pointed or tangent"),
    }
}

fn loft(s: &mut Session, p: &Value) -> Result<Value> {
    super::extrude_component::construct(s, p, "solid.loft", loft_body)
}

/// The loft `p` asks for, in the active component.
fn loft_body(s: &mut Session, p: &Value) -> Result<Value> {
    let kind = loft_kind(s, p)?;
    add_feature(s, p, kind)
}

/// The flat 3D loop a loft section on `sketch` takes when it names no profile (#32026): the
/// sketch's only one, where it has no profile in its own plane; none where it has one (that
/// profile, as before). Several and no profile: refused, naming how to pick one.
fn lone_3d_loop(s: &Session, sketch: u64, cmd: &str) -> Result<Option<usize>> {
    let st = s.model.state();
    let Some(ss) = st.sketch(sketch) else { return Ok(None) };
    if !ss.profiles.is_empty() {
        return Ok(None);
    }
    match ss.profiles_3d.len() {
        0 => Ok(None),
        1 => Ok(Some(0)),
        n => Err(bad(
            cmd,
            format!(
                "the section's sketch has no profile in its plane and {n} flat 3D loops: pick one with `profiles_3d: [index]` (sketch.inspect lists them)"
            ),
        )),
    }
}

/// The section list, before a sketch or a face is looked up.
pub(crate) fn loft_sections_form(value: Option<&Value>) -> Result<&[Value]> {
    let cmd = "solid.loft";
    let list = value.and_then(Value::as_array).ok_or_else(|| bad(cmd, "`sections` must be a list"))?;
    if list.len() < 2 || list.len() > 50 {
        return Err(bad(cmd, "a loft needs 2…50 sections"));
    }
    Ok(list)
}

/// A section's face pick, or none for a sketch section.
pub(crate) fn loft_face_form(sec: &Value) -> Result<Option<(Vec3, Option<&str>)>> {
    let cmd = "solid.loft";
    let Some(face) = sec.get("face").filter(|v| !v.is_null()) else { return Ok(None) };
    if sec.get("sketch").is_some_and(|v| !v.is_null()) {
        return Err(bad(cmd, "a section takes `sketch` or `face`, not both"));
    }
    let at = vec3(face).ok_or_else(|| bad(cmd, "`sections[].face` must be a point [x, y, z] on a planar face"))?;
    let body = match sec.get("body") {
        None | Some(Value::Null) => None,
        Some(Value::String(name)) => Some(name.as_str()),
        Some(_) => return Err(bad(cmd, "`sections[].body` must be the name of the face's body")),
    };
    Ok(Some((at, body)))
}

/// The Loft feature `solid.loft` makes with `p` (a face section adds its sketch to `s`).
pub(super) fn loft_kind(s: &mut Session, p: &Value) -> Result<FeatureKind> {
    let cmd = "solid.loft";
    let list = loft_sections_form(p.get("sections"))?;
    let given = super::edge_rail::included(s, p, cmd)?;
    let p = &*given;
    let mut sections = Vec::new();
    let mut face_points: Vec<Vec3> = Vec::new();
    for sec in list {
        // A 3D loop is a section of its own: a face or an apex point beside one would drop it.
        let loop_3d_given = match sec.get("profiles_3d") {
            None | Some(Value::Null) => false,
            Some(Value::Array(a)) => !a.is_empty(),
            Some(_) => true,
        };
        if loop_3d_given {
            for other in ["face", "point"] {
                if sec.get(other).is_some_and(|v| !v.is_null()) {
                    return Err(bad(cmd, format!("a section takes `{other}` or `profiles_3d`, not both")));
                }
            }
        }
        // A planar body face is a section, as it is Extrude's profile: its boundary is projected
        // into a sketch on it, which follows the face (#21216).
        if let Some((at, body)) = loft_face_form(sec)? {
            // A later section seen at the same point as an earlier one (parts placed apart) is the
            // face under its own pick.
            let nth = face_points.iter().filter(|q| **q == at).count();
            face_points.push(at);
            let under = if body.is_none() && nth > 0 { super::face::body_under_pick(s, at, nth) } else { None };
            let body = body.or(under.as_deref());
            // The face's refusals name Extrude's `face_body`, which a section calls `body`.
            let (sketch, inside, _) = super::face::sketch_of_face(s, at, cmd, body, false).map_err(|e| match e {
                EngineError::BadParams { cmd, msg } => EngineError::BadParams { cmd, msg: msg.replace("`face_body`", "the section's `body`") },
                e => e,
            })?;
            s.active_sketch = None;
            s.sketching_view = None;
            if sec.get("tip").is_some_and(|v| !v.is_null()) {
                return Err(bad(cmd, "`tip` goes with a section's `point`"));
            }
            sections.push(solidcraft_doc::LoftSection {
                sketch: SketchId(sketch),
                profiles: ProfileSel::Points { points: vec![inside] },
                point: None,
                tip: LoftTip::Pointed,
                loop_3d: Vec::new(),
            });
            continue;
        }
        let sketch = sketch_id(s, sec.get("sketch"), cmd, "sections[].sketch")?;
        // A sketch point closes the loft to an apex.
        if let Some(pt) = str_(sec, "point") {
            let st = s.model.state();
            // A sketch that is not built here (a redefined loft reads the design at its own place
            // in the timeline, where a later sketch has no points yet) is refused for that, in the
            // words a profile section's sketch is (#32220), not as a point it lacks.
            let Some(ss) = st.sketch(sketch) else {
                return Err(bad(cmd, format!("unknown sketch `{}` (it must come earlier in the timeline)", s.doc.feature_label(sketch))));
            };
            if ss.sketch.point_by_ref(pt).is_none() {
                return Err(bad(cmd, format!("no point `{pt}` in the section's sketch")));
            }
            let tip = match sec.get("tip") {
                None | Some(Value::Null) => LoftTip::Pointed,
                Some(v) => loft_tip_form(v).map_err(|e| bad(cmd, e))?,
            };
            sections.push(solidcraft_doc::LoftSection {
                sketch: SketchId(sketch),
                profiles: solidcraft_doc::ProfileSel::All,
                point: Some(pt.to_string()),
                tip,
                loop_3d: Vec::new(),
            });
            continue;
        }
        if sec.get("tip").is_some_and(|v| !v.is_null()) {
            return Err(bad(cmd, "`tip` goes with a section's `point`"));
        }
        // A flat loop of a 3D sketch (#32026): picked by `profiles_3d`, or the sketch's only one
        // where it has no profile of its own plane. It is kept by its outline's curves, which
        // find it again however the sketch's loops come to be numbered.
        let mut picked = super::surface::profiles_3d_param(sec, cmd)?;
        // `profiles` left out, null or empty says nothing beside a 3D loop.
        let no_profiles = match sec.get("profiles") {
            None | Some(Value::Null) => true,
            Some(Value::Array(a)) => a.is_empty(),
            Some(_) => false,
        };
        if picked.is_empty() && sec.get("profiles").is_none() {
            picked.extend(lone_3d_loop(s, sketch, cmd)?);
        }
        let (profiles, loop_3d) = if picked.is_empty() {
            (profiles_or_default(s, sec, sketch, cmd)?, Vec::new())
        } else {
            if !no_profiles {
                return Err(bad(cmd, "a section takes `profiles` or `profiles_3d`, not both"));
            }
            let &[i] = picked.as_slice() else { return Err(bad(cmd, "a loft section takes one 3D loop: `profiles_3d: [index]`")) };
            let st = s.model.state();
            let loops = st.sketch(sketch).map(|ss| ss.closed_3d_loops());
            let found = match loops.as_ref().and_then(|l| l.get(i)) {
                Some(l @ solidcraft_sketch::ClosedLoop3D::Planar(_)) => l,
                Some(solidcraft_sketch::ClosedLoop3D::Spatial(_)) => {
                    return Err(bad(
                        cmd,
                        format!(
                            "3D loop {i} of the section's sketch lies in no plane, and a loft section needs a flat loop (sketch.inspect lists that loop with `planar: false`)"
                        ),
                    ));
                }
                None => {
                    let n = loops.as_ref().map_or(0, |l| l.iter().count());
                    return Err(bad(cmd, format!("the section's sketch has no 3D loop {i} (it has {n}; sketch.inspect lists them as profiles_3d)")));
                }
            };
            (ProfileSel::Indices { indices: Vec::new() }, found.outline_ids())
        };
        sections.push(solidcraft_doc::LoftSection { sketch: SketchId(sketch), profiles, point: None, tip: LoftTip::Pointed, loop_3d });
    }
    let (rails, rail_fit) = guide_rails(s, p, cmd, "loft", None)?;
    let centerline = loft_centerline(s, p, cmd)?;
    if !rails.is_empty() && sections.iter().any(|sec| sec.tip == LoftTip::Tangent) {
        return Err(bad(cmd, "not supported yet: a tangent `tip` on a loft that follows `rails`"));
    }
    let operation = operation(p, cmd)?;
    let sketches: Vec<u64> = sections.iter().map(|sec| sec.sketch.0).collect();
    let target_features = feature_body_refs(s, p, "target_features", cmd)?;
    let mut targets = face_join_targets(s, p, operation, &sketches, cmd)?;
    if operation == Operation::Join
        && string_list(cmd, p, "targets")?.is_empty()
        && target_features.is_empty()
        && !all_bodies_touched(p, cmd)?
        && string_list(cmd, p, "participants")?.is_empty()
    {
        let st = s.model.state();
        let candidates: Vec<_> = st
            .bodies
            .iter()
            .filter(|b| if targets.is_empty() { s.doc.model_body_component(b) == s.active_component } else { targets.iter().any(|t| t.0 == b.name) })
            .collect();
        // Capture the visible subset now: showing a body later or reopening the design must
        // not let an existing loft consume it (#1988). Keep the usual scope when none is hidden.
        if candidates.iter().any(|b| !s.body_visible(&b.name)) {
            targets = candidates.iter().filter(|b| s.body_visible(&b.name)).map(|b| BodyName(b.name.clone())).collect();
            // Empty targets mean automatic scope, not "no bodies". Never fall back to that
            // scope when every candidate is hidden; an explicit target can still choose one.
            if targets.is_empty() {
                return Err(bad(cmd, "no visible body to join; show a body, choose explicit targets, or use New Body"));
            }
        }
    }
    let (connectors, leave) = loft_shape_params(p, cmd, sections.len())?;
    let continuity = loft_continuity_param(p, cmd)?;
    let keep_circle_starts = match p.get("keep_circle_starts") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`keep_circle_starts` must be true or false"))?,
    };
    Ok(FeatureKind::Loft {
        sections,
        operation,
        targets,
        target_features,
        rails,
        rail_fit,
        centerline,
        connectors,
        leave,
        continuity,
        keep_circle_starts,
        rails_leaning: false,
        measured_spacing: true,
        measured_ends: true,
    })
}

/// The curve ids of a centerline belong to one sketch, unlike a guide rail's.
pub(crate) fn loft_centerline_curves(cmd: &str, given: &Value) -> Result<Vec<String>> {
    let curves = string_list(cmd, given, "curves")?;
    if curves.is_empty() || curves.len() > 1000 {
        return Err(bad(cmd, "the centerline's `curves` must list 1…1000 curve ids in order"));
    }
    Ok(curves)
}

/// A loft's `centerline` (`{sketch, curves}`): one chain of curves of one sketch, saved as a
/// guide rail is. What the chain must be (lines, arcs and splines, crossing every section's plane) is the
/// design's evaluation to check.
pub(super) fn loft_centerline(s: &Session, p: &Value, cmd: &str) -> Result<Option<SweepRail>> {
    let given = match p.get("centerline") {
        None | Some(Value::Null) => return Ok(None),
        Some(v @ Value::Object(_)) => v,
        Some(_) => return Err(bad(cmd, "`centerline` must be one chain of curves: {sketch, curves: [ids]}")),
    };
    if given.get("sketch").is_none_or(Value::is_null) {
        return Err(bad(cmd, "the centerline needs the `sketch` its curves are in"));
    }
    let sketch = sketch_id(s, given.get("sketch"), cmd, "centerline.sketch")?;
    let curves = loft_centerline_curves(cmd, given)?;
    Ok(Some(SweepRail { sketch: SketchId(sketch), curves: curves.into_iter().map(solidcraft_doc::PathEntry::OfPathSketch).collect() }))
}

fn thread(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.thread";
    let grouped = p.get("faces").is_some();
    let single_face_selection = match p.get("single_face_selection") {
        None => false,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err(bad(cmd, "`single_face_selection` must be a boolean")),
    };
    let point = |v: &Value| vec3(v).or_else(|| v.get("point").and_then(vec3));
    let faces = if let Some(value) = p.get("faces") {
        if p.get("face").is_some() {
            return Err(bad(cmd, "give `face` or `faces`, not both"));
        }
        let values = value
            .as_array()
            .filter(|values| !values.is_empty() && values.len() <= 1024)
            .ok_or_else(|| bad(cmd, "`faces` must contain between 1 and 1024 points on cylindrical faces"))?;
        let mut faces = Vec::with_capacity(values.len());
        for value in values {
            let face = point(value).ok_or_else(|| bad(cmd, "`faces` must be finite points [x, y, z] on cylindrical faces"))?;
            faces.push(face);
        }
        faces
    } else {
        vec![p.get("face").and_then(point).ok_or_else(|| bad(cmd, "`face` must be a point [x, y, z] on a cylindrical face"))?]
    };
    // A single `face` that names its body names one that exists (the plural form checks below).
    if !grouped && let Some(name) = p.get("face").and_then(|f| f.get("body")).filter(|b| !b.is_null()) {
        let name = name.as_str().ok_or_else(|| bad(cmd, "`face.body` must be a body name"))?;
        if !s.model.state().bodies.iter().any(|body| body.name == name) {
            return Err(bad(cmd, format!("no body named `{name}` (the body of `face`)")));
        }
    }
    let (face, additional_faces) = faces.split_first().ok_or_else(|| bad(cmd, "pick a cylindrical face to thread"))?;
    if single_face_selection && (!grouped || !additional_faces.is_empty()) {
        return Err(bad(cmd, "`single_face_selection` requires exactly one body-qualified entry in `faces`"));
    }
    let state = s.model.state();
    let mut target_bodies: Vec<solidcraft_doc::BodyName> = Vec::new();
    let mut owner = None;
    if grouped {
        for value in p.get("faces").and_then(Value::as_array).into_iter().flatten() {
            let name = value.get("body").and_then(Value::as_str).ok_or_else(|| bad(cmd, "each entry of `faces` must be {body, point}"))?;
            let mut matches = state.bodies.iter().filter(|body| body.name == name);
            let body = matches
                .next()
                .filter(|_| matches.next().is_none())
                .ok_or_else(|| bad(cmd, format!("Thread target body `{name}` is missing or ambiguous")))?;
            let component = s.doc.model_body_component(body);
            if owner.is_some_and(|owner| owner != component) {
                return Err(bad(
                    cmd,
                    "all faces of one Thread feature must belong to the same component; create a separate Thread feature for each component",
                ));
            }
            owner = Some(component);
            target_bodies.push(body.name.clone().into());
        }
    }
    use solidcraft_doc::thread_forms::{SteepFlank, ThreadHand, ThreadItem, ThreadTip};
    use solidcraft_kernel::threads as kernel_threads;
    use solidcraft_kernel::threads::ThreadProfile;
    // The designation, kept as given: the thread service reads it, with a class it writes after the
    // size (`1/4-20 UNC-2A`). The tolerance class may be given as `class` instead.
    let designation = str_(p, "designation").map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    // The size the designation comes to now: a text parameter or expression evaluated, a
    // designation as written.
    let evaluated_designation = designation.as_deref().map(|text| s.doc.eval_thread_designation(text, &s.doc.param_values().0));
    let class = str_(p, "class").map(|c| c.trim().to_string()).filter(|c| !c.is_empty());
    if class.is_some() && designation.is_none() {
        return Err(bad(cmd, "`class` needs `designation` (the size it is a class of)"));
    }
    // `form`, the older name of `series`, is gone: a call names the series itself.
    if p.get("form").is_some() {
        return Err(bad(cmd, super::threads::FORM_IS_GONE));
    }
    // The series asked for (blank: left out).
    let asked = match str_(p, "series").map(str::trim).filter(|t| !t.is_empty()) {
        Some(named) => Some(super::threads::series_named(named).ok_or_else(|| bad(cmd, super::threads::unknown_series(named)))?),
        None => None,
    };
    let starts = match p.get("starts") {
        None | Some(Value::Null) => 1,
        Some(v) => v.as_u64().filter(|n| (1..=8).contains(n)).ok_or_else(|| bad(cmd, "`starts` must be a whole number from 1 to 8"))? as u32,
    };
    // The thread the designation names, as the thread service reads it, of the series asked for,
    // and with no other class written in it than `class`.
    let named = match &evaluated_designation {
        Some(t) => {
            let thread = super::threads::read_thread(t).map_err(|e| bad(cmd, e))?;
            if let Some(asked) = asked {
                super::threads::check_series(&thread, asked, t).map_err(|e| bad(cmd, e))?;
            }
            if let (Some(given), Some(written)) = (&class, &thread.class)
                && given != written
            {
                return Err(bad(cmd, format!("`{t}` writes class {written}, not {}", brief(given))));
            }
            Some(thread)
        }
        None => None,
    };
    // Stored at creation or redefinition: the designation's series, else the one asked for (its
    // sizes are those automatic sizing picks from), else ISO metric coarse. The Custom series lists
    // no sizes: a custom thread is its designation.
    let series = named.as_ref().map(|t| t.series).or(asked).unwrap_or_else(solidcraft_doc::thread_forms::default_series);
    if designation.is_none() && series == ThreadItem::Custom {
        return Err(bad(cmd, solidcraft_doc::thread_forms::CUSTOM_NEEDS_DESIGNATION));
    }
    let hand = match str_(p, "hand") {
        None | Some("right") => ThreadHand::Right,
        Some("left") => ThreadHand::Left,
        Some("both") => ThreadHand::Both,
        Some(h) => return Err(bad(cmd, format!("unknown hand `{h}` (right, left or both)"))),
    };
    let steep_flank = match str_(p, "steep_flank") {
        None | Some("end") => SteepFlank::End,
        Some("start") => SteepFlank::Start,
        Some(h) => return Err(bad(cmd, format!("unknown steep_flank `{h}` (start or end)"))),
    };
    // A buttress profile's teeth have a steep flank: the series' profile, as the thread service's
    // catalogue gives it, or a custom thread's, its designation's (`S`, `Butt`).
    let profile = match &named {
        Some(t) if t.series == ThreadItem::Custom => kernel_threads::find(&t.designation).ok().map(|found| found.form.profile),
        _ => Some(kernel_threads::item(series).profile),
    };
    let buttress = profile == Some(ThreadProfile::Buttress);
    if p.get("steep_flank").is_some() && !buttress {
        return Err(bad(cmd, "`steep_flank` is for a buttress thread (buttress_metric, buttress_inch, or a custom `S` or `Butt` profile)"));
    }
    let tip = match str_(p, "tip") {
        None | Some("none") => ThreadTip::None,
        Some("start") => ThreadTip::Start,
        Some("end") => ThreadTip::End,
        Some("both") => ThreadTip::Both,
        Some("chamfer") => {
            return Err(bad(cmd, "tip `chamfer` is now `both` (every free end), `start` (the start only) or `end` (the far end only)"));
        }
        Some(t) => return Err(bad(cmd, format!("unknown tip `{t}` (none, start, end or both)"))),
    };
    let angled = |key: &str, kind: Kind| -> Result<Option<Expr>> {
        let e = expr(p, key);
        if let Some(e) = &e {
            check_expr(s, e, kind, cmd, key)?;
        }
        Ok(e)
    };
    let chamfer_angle = angled("chamfer_angle", Kind::Angle)?;
    let chamfer_depth = angled("chamfer_depth", Kind::Length)?;
    if tip == ThreadTip::None && (chamfer_angle.is_some() || chamfer_depth.is_some()) {
        return Err(bad(cmd, "`chamfer_angle` and `chamfer_depth` go with a chamfered tip (`tip: start`, `end` or `both`)"));
    }
    if p.get("ease_in").is_some() {
        return Err(bad(
            cmd,
            "`ease_in` is gone: a thread's start runs off its free end, plain or chamfered (`tip: start`); fade the inner end with `ease_out`",
        ));
    }
    let ease_out = runout_param(s, p, cmd, "ease_out")?;
    let length = optional_expr(p, "length", cmd)?;
    if let Some(l) = &length {
        check_expr(s, l, Kind::Length, cmd, "length")?;
    }
    let offset = optional_expr(p, "offset", cmd)?;
    if let Some(o) = &offset {
        check_expr(s, o, Kind::Length, cmd, "offset")?;
        let value = built_length(s, o).map_err(|err| bad(cmd, format!("offset: {err}")))?;
        if !(value >= 0.0 && value.is_finite()) {
            return Err(bad(cmd, solidcraft_doc::THREAD_OFFSET_NEGATIVE));
        }
        if value > 0.0 && tip == ThreadTip::Start {
            return Err(bad(cmd, solidcraft_doc::THREAD_OFFSET_WITH_TIP));
        }
    }
    let up_to = match p.get("up_to") {
        None | Some(Value::Null) => None,
        Some(v) => {
            // A point is `[x, y, z]`, `{x, y, z}` or `{point}` (as a `face` is); a plane is a name,
            // an id or an object holding an `origin`, a `normal`, `x_dir` or `y_dir`.
            let point = vec3(v).or_else(|| v.get("point").and_then(vec3));
            let plane_object = v.as_object().is_some_and(|o| ["face", "origin", "normal", "x_dir", "y_dir"].iter().any(|k| o.contains_key(*k)));
            match point {
                Some(q) => Some(solidcraft_doc::ThreadLimit::Face(FacePick(q))),
                // An object that is neither a point nor a plane says what `up_to` takes.
                None if v.is_object() && !plane_object => {
                    return Err(bad(cmd, format!("`up_to` must be a point [x, y, z] or {{x, y, z}}, or a plane ({PLANE_FORMS})")));
                }
                None => Some(solidcraft_doc::ThreadLimit::Plane(plane_param(s, Some(v), cmd)?)),
            }
        }
    };
    match (str_(p, "extent"), &length, &up_to) {
        (None, Some(_), Some(_)) => return Err(bad(cmd, "give `length` or `up_to`, not both")),
        (None, ..) | (Some("full"), None, None) | (Some("length"), Some(_), None) | (Some("up_to"), None, Some(_)) => {}
        (Some("full"), ..) => return Err(bad(cmd, "`extent: full` runs the whole face: it takes no `length` or `up_to`")),
        (Some("length"), ..) => return Err(bad(cmd, "`extent: length` needs `length` (and no `up_to`)")),
        (Some("up_to"), ..) => return Err(bad(cmd, "`extent: up_to` needs `up_to` (and no `length`)")),
        (Some(e), ..) => return Err(bad(cmd, format!("unknown extent `{e}` (full, length or up_to)"))),
    }
    let from = match p.get("from") {
        None | Some(Value::Null) => None,
        Some(v) => Some(Position(vec3(v).ok_or_else(|| bad(cmd, "`from` must be a point [x, y, z] near the end the thread starts at"))?)),
    };
    let modeled = p.get("modeled").and_then(Value::as_bool).unwrap_or(false);
    let to_bottom = match p.get("to_bottom") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err(bad(cmd, "`to_bottom` must be a boolean")),
    };
    if to_bottom && !modeled {
        return Err(bad(cmd, "`to_bottom` is cut only on a modelled thread (`modeled: true`)"));
    }
    if to_bottom && ease_out.is_some() {
        return Err(bad(cmd, "`to_bottom` runs the groove square down to the bottom: give it or `ease_out`, not both"));
    }
    // A value that is no length is refused, as the strict schema check refuses it; left out or
    // null, there is no clearance.
    let clearance = p.get("clearance").filter(|v| !v.is_null()).map(|_| req_expr(cmd, p, "clearance")).transpose()?;
    if let Some(c) = &clearance {
        check_expr(s, c, Kind::Length, cmd, "clearance")?;
        // as the thread evaluates it: a bare number beside a parameter in the design's unit
        let value = solidcraft_doc::Document::eval_as_features(&s.doc.evaluation_values(), c, Kind::Length)
            .map_err(|err| bad(cmd, format!("clearance: {err}")))?;
        if !(value >= 0.0 && value.is_finite()) {
            return Err(bad(cmd, solidcraft_doc::THREAD_CLEARANCE_NEGATIVE));
        }
        if value > 0.0 && !modeled {
            return Err(bad(cmd, solidcraft_doc::THREAD_CLEARANCE_COSMETIC));
        }
    }
    let designation_is_none = designation.is_none();
    let continuous_flanks = match p.get("continuous_flanks") {
        None => true,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err(bad(cmd, "`continuous_flanks` must be a boolean")),
    };
    let cone_tip = match p.get("cone_tip") {
        None => true,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err(bad(cmd, "`cone_tip` must be a boolean")),
    };
    let start_on_face = match p.get("start_on_face") {
        None => true,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err(bad(cmd, "`start_on_face` must be a boolean")),
    };
    let kind = FeatureKind::Thread {
        face: FacePick(*face),
        designation,
        class,
        length,
        offset,
        modeled,
        continuous_flanks,
        cone_tip,
        start_on_face,
        from,
        up_to,
        series,
        hand,
        starts,
        ease_out,
        to_bottom,
        clearance,
        tip,
        chamfer_angle,
        chamfer_depth,
        steep_flank,
        // Only a thread saved before holes were sized by nominal diameter, edited by `timeline.redefine`.
        old_auto_size: designation_is_none && bool_(p, "old_auto_size").unwrap_or(false),
        // Never given: a thread made or redefined now sets its face to the thread's size. Only the
        // format note keeps an older design's modelled thread's face as drawn.
        face_as_drawn: false,
        // Never given either: a thread made or redefined now saves its series. Only the format note
        // has an older design's Thread take its series from its designation's words.
        series_from_designation: false,
        additional_faces: additional_faces.iter().copied().map(FacePick).collect(),
        target_bodies,
        single_face_selection,
    };
    let mut v = add_feature(s, p, kind)?;
    append_thread_advice(s, &mut v);
    let st = s.model.state();
    let feature = v.get("feature").and_then(Value::as_u64).ok_or_else(|| EngineError::Internal(cmd.into(), "the new feature has no id".into()))?;
    let name = v.get("name").and_then(Value::as_str).ok_or_else(|| EngineError::Internal(cmd.into(), "the new feature has no name".into()))?;
    let threads: Vec<ModelThread> = st.threads.iter().filter(|t| t.feature == feature).map(ModelThread::from).collect();
    let reply = ThreadFeatureResult {
        feature,
        name: name.to_string(),
        thread: st.threads.iter().find(|t| t.feature == feature).map(ModelThread::from),
        threads: grouped.then_some(threads),
        // A groove that could not be run down to a shoulder says so.
        warning: v.get("warning").and_then(Value::as_str).map(str::to_string),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Internal(cmd.into(), e.to_string()))
}

/// A thread's `length` past the end of its shaft's face is cut to the face, which the reply says for
/// a new thread and a redefined one (#9088), as a tapped hole's `thread_depth` does. It is advice for
/// the call, not a warning the feature keeps, and a hole's thread gets none: a length longer than a
/// wall the drill goes right through is nothing wrong (#34136).
pub(super) fn append_thread_advice(s: &Session, reply: &mut Value) {
    let Some(feature) = reply.get("feature").and_then(Value::as_u64).and_then(|id| s.doc.feature(id)) else { return };
    let FeatureKind::Thread { length: Some(length), offset, .. } = &feature.kind else { return };
    let vals = s.doc.evaluation_values();
    let read = |e: &Expr| solidcraft_doc::Document::eval_as_features(&vals, e, Kind::Length).ok();
    let Some(length) = read(length) else { return };
    let offset = offset.as_ref().and_then(read).unwrap_or(0.0);
    // The state right after the thread: a later cut can leave a shorter piece of it.
    let Some(st) = s.model.result(feature.id).map(|result| &result.state) else { return };
    let cosmetic = st.threads.iter().filter(|t| t.feature == feature.id);
    let threads: Vec<_> = cosmetic.chain(st.modelled_threads.get(&feature.id).into_iter().flatten()).filter(|t| !t.internal).collect();
    // A length within a thousandth of a pitch of the face's is the face's, as the thread takes it.
    let short: Vec<f64> = threads.iter().filter(|t| length > t.end - t.start + t.pitch * 1e-3).map(|t| t.end - t.start).collect();
    let Some(shortest) = short.iter().copied().reduce(f64::min) else { return };
    let show = |v: f64| (v * 1e6).round() / 1e6;
    let (length, face) = (show(length), show(shortest));
    let past = if offset > 0.0 { " left past its offset" } else { "" };
    let note = if threads.len() > 1 {
        let (some, all) = (short.len(), threads.len());
        format!(
            "thread length {length} mm is longer than {some} of its {all} faces, the shortest {face} mm{past}; threaded along the whole face there"
        )
    } else {
        format!("thread length {length} mm is longer than the {face} mm face{past}; threaded along the whole face")
    };
    append_reply_warning(reply, &note);
}

fn pipe(s: &mut Session, p: &Value) -> Result<Value> {
    super::extrude_component::construct(s, p, "solid.pipe", pipe_body)
}

fn pipe_body(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.pipe";
    // The path is a chain of a body's edges (#16084) or the curves of a sketch, as a sweep's.
    let (path_sketch, path, path_body, path_edges) = one_sketch_path(s, p, cmd)?;
    let diameter = req_expr(cmd, p, "diameter")?;
    check_expr(s, &diameter, Kind::Length, cmd, "diameter")?;
    let wall = optional_expr(p, "wall", cmd)?;
    if let Some(w) = &wall {
        // A wall is a thickness. A word such as "hollow" is not one, and the message says so
        // instead of naming an unknown parameter (#18344).
        check_expr(s, w, Kind::Length, cmd, "wall").map_err(|_| bad(cmd, "the wall must be a thickness, such as 2 mm"))?;
    }
    let target_features = feature_body_refs(s, p, "target_features", cmd)?;
    add_feature(
        s,
        p,
        FeatureKind::Pipe {
            path_sketch: SketchId(path_sketch),
            path,
            path_body,
            path_edges,
            diameter,
            wall,
            operation: operation(p, cmd)?,
            targets: string_list(cmd, p, "targets")?.into_iter().map(BodyName).collect(),
            target_features,
        },
    )
}

/// Whether the two lists hold the same things, in whatever order and however often.
fn same_members<T: PartialEq>(a: &[T], b: &[T]) -> bool {
    a.iter().all(|x| b.contains(x)) && b.iter().all(|x| a.contains(x))
}

fn bounding_solid(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.bounding_solid";
    let margin = optional_expr(p, "margin", cmd)?.unwrap_or_else(|| "0".into());
    check_expr(s, &margin, Kind::Length, cmd, "margin")?;
    let margins = match p.get("margins").and_then(Value::as_array) {
        Some(a) if a.len() == 6 => {
            let e: Vec<String> = a.iter().map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())).collect();
            for x in &e {
                check_expr(s, x, Kind::Length, cmd, "margins")?;
            }
            Some([e[0].clone().into(), e[1].clone().into(), e[2].clone().into(), e[3].clone().into(), e[4].clone().into(), e[5].clone().into()])
        }
        Some(_) => return Err(bad(cmd, "`margins` must have six values: -X, +X, -Y, +Y, -Z, +Z")),
        None => None,
    };
    let bodies: Vec<BodyName> = string_list(cmd, p, "bodies")?.into_iter().map(BodyName).collect();
    let body_features = feature_body_refs(s, p, "body_features", cmd)?;
    if p.get("component").is_none_or(Value::is_null) {
        let bodies = crate::frames::from_first_placement(s, bodies);
        // A box saved before it followed the parts it is around stays where it was while an edit
        // keeps its bodies, in whatever order. Around other bodies it is a new box.
        let stays = matches!(
            s.redefining.and_then(|id| s.doc.feature(id)).map(|f| &f.kind),
            Some(FeatureKind::BoundingSolid { bodies: old, body_features: made_by, contents: false, placed: false, .. })
                if same_members(old, &bodies) && same_members(made_by, &body_features)
        );
        return add_feature(s, p, FeatureKind::BoundingSolid { bodies, body_features, margin, contents: false, margins, placed: !stays });
    }
    if !bodies.is_empty() || !body_features.is_empty() {
        return Err(bad(cmd, "give `bodies` or `component`, not both"));
    }
    let component = super::component::component(s, p, "component", cmd)?;
    envelope_in(s, p, component, margin, margins)
}

/// Add an envelope of `component` (a Bounding Solid of its contents, grown by `margin`, or by
/// `margins` per side) with the feature parameters `p` (`name`, `body_name`). It is made in the
/// component it bounds, in its frame, as if that component were active.
pub(crate) fn envelope_in(s: &mut Session, p: &Value, component: u64, margin: Expr, margins: Option<[Expr; 6]>) -> Result<Value> {
    // Two envelopes of one component would each stand in for the other and its contents.
    if s.doc.features.iter().any(|f| f.component == component && matches!(f.kind, FeatureKind::BoundingSolid { contents: true, .. })) {
        return Err(bad("solid.bounding_solid", "the component already has an envelope"));
    }
    let kind = FeatureKind::BoundingSolid { bodies: Vec::new(), body_features: Vec::new(), margin, contents: true, margins, placed: false };
    // A component a link keeps is its linked design's. `Session::execute` refuses a feature put
    // into one after the command, which made and evaluated the envelope first, then evaluated the
    // design again without it: refused here before anything is made, in the same words (#32461).
    let name = str_(p, "name").map(str::trim).filter(|n| !n.is_empty()).map_or_else(|| s.doc.unique_name(kind.base_name()), str::to_string);
    if let Some(why) = super::component_link::kept_feature_refusal(s, &name, component) {
        return Err(bad(UNKNOWN_COMMAND, why));
    }
    let active = (s.active_component, s.active_occurrence_path.take());
    s.active_component = component;
    let out = add_feature(s, p, kind);
    (s.active_component, s.active_occurrence_path) = active;
    out
}

fn scale(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.scale";
    let bodies = string_list(cmd, p, "bodies")?;
    let body_features = feature_body_refs(s, p, "body_features", cmd)?;
    if bodies.is_empty() && body_features.is_empty() {
        return Err(bad(cmd, "`bodies` must list bodies"));
    }
    // Two placements of one body are one name by now (`frames::Mapper::scaled_bodies`).
    refuse_listed_twice(cmd, &body_picks(&bodies, &[]), redefined(s))?;
    if !body_features.is_empty() {
        check_feature_body_frames(s, cmd, &bodies, &body_features, "scaled")?;
    }
    let size = p.get("size").filter(|v| !v.is_null());
    if size.is_some() && ["factor", "factors"].iter().any(|k| p.get(*k).is_some_and(|v| !v.is_null())) {
        return Err(bad(cmd, "give `size`, `factor` or `factors`, not two of them"));
    }
    if size.is_some() {
        // The bodies as every earlier step leaves them.
        s.flush_deferred_edits();
    }
    // Two copies of one part name the same body: scaled once, it has the size asked for.
    let bodies = if size.is_some() { resolved_body_names(s, &bodies, &[]) } else { bodies };
    let sized = size.map(|size| super::scale_size::factors(s, size, &bodies, &body_features)).transpose()?;
    let factors: Option<[Expr; 3]> = match p.get("factors").and_then(Value::as_array) {
        _ if sized.is_some() => sized,
        Some(a) if a.len() == 3 => {
            let e: Vec<String> = a.iter().map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())).collect();
            for x in &e {
                check_expr(s, x, Kind::Unitless, cmd, "factors")?;
            }
            Some([e[0].clone().into(), e[1].clone().into(), e[2].clone().into()])
        }
        Some(_) => return Err(bad(cmd, "`factors` must have three values")),
        None => None,
    };
    let factor = match (&factors, optional_expr(p, "factor", cmd)?) {
        (_, Some(f)) => f,
        (Some(_), None) => "1".into(),
        (None, None) => return Err(bad(cmd, "give `factor`, `factors` or `size`")),
    };
    check_expr(s, &factor, Kind::Unitless, cmd, "factor")?;
    // Both given: a `factor` beside `factors` was dropped without a word. A `factor` of 1 is the
    // same as none, as a design saved with one reads back. A `factor` that every one of `factors`
    // equals to 1e-4 of its size (so [2.0001, 2, 2] beside 2) is the same scale, and passes.
    let near = |f: f64, x: f64| (f - x).abs() <= 1e-4 * f.abs().max(x.abs()).max(1e-9);
    let unitless = |e: &Expr| typed_value(&s.doc, e, Kind::Unitless);
    if let (Some(fs), Some(f)) = (&factors, optional_expr(p, "factor", cmd)?)
        && let (Ok(f), Ok(x), Ok(y), Ok(z)) = (unitless(&f), unitless(&fs[0]), unitless(&fs[1]), unitless(&fs[2]))
        && (f - 1.0).abs() > 1e-9
        && !(near(f, x) && near(f, y) && near(f, z))
    {
        return Err(bad(
            cmd,
            format!(
                "`factor` {f} and `factors` [{x}, {y}, {z}] both scale the bodies: give `factor` for the same scale on every axis, or `factors` for one per axis, not both"
            ),
        ));
    }
    let origin = opt_vec3(cmd, p, "origin")?.unwrap_or(Vec3::ZERO);
    // What it scales about, found again each time the design updates: `"centre"` (the bodies'
    // centre) or a reference (a vertex, face, edge or sketch point), which follows the model. A
    // fixed `origin` stays where it is.
    let about = match p.get("about") {
        None | Some(Value::Null) => None,
        Some(_) if p.get("origin").is_some_and(|o| !o.is_null()) => return Err(bad(cmd, "give `origin` or `about`, not both")),
        Some(Value::String(c)) if c == "centre" || c == "center" => Some(solidcraft_doc::ScaleAbout::Centre),
        // A pick on the placed model is named on the body under it, which the pick was taken into
        // the frame of: another body whose own frame has a face there is not taken instead.
        Some(v) => Some(solidcraft_doc::ScaleAbout::Pick {
            at: match picked_body(s, v) {
                Some(body) => super::construct::geo_on_body(s, Some(v), cmd, "about", &body)?,
                None => super::construct::geo(s, Some(v), cmd, "about")?,
            },
        }),
    };
    add_feature(
        s,
        p,
        FeatureKind::Scale {
            bodies: bodies.into_iter().map(BodyName).collect(),
            body_features,
            origin: Position(origin),
            about,
            factor,
            factors,
            turn: None,
            keeps_thread_records: false,
        },
    )
}

fn delete_face(s: &mut Session, p: &Value) -> Result<Value> {
    let faces = face_points(s, p, "face.delete")?;
    let picked = faces_body(s, p, &faces);
    let heal = bool_(p, "heal").unwrap_or(true);
    let grow = bool_(p, "grow").unwrap_or(true);
    add_face_feature(
        &picked,
        s,
        p,
        FeatureKind::DeleteFace { faces: faces.into_iter().map(FacePick).collect(), body: picked.body.clone().map(BodyName), heal, grow },
    )
}

fn offset_face(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.offset_face";
    let faces = face_points(s, p, cmd)?;
    let picked = faces_body(s, p, &faces);
    let distance = req_expr(cmd, p, "distance")?;
    check_expr(s, &distance, Kind::Length, cmd, "distance")?;
    add_face_feature(
        &picked,
        s,
        p,
        FeatureKind::OffsetFace { faces: faces.into_iter().map(FacePick).collect(), distance, body: picked.body.clone().map(BodyName) },
    )
}

/// Check motion in the frame it was given in. The frame mapper uses this before composing
/// expressions, so an invalid coordinate cannot disappear while mapping to the owner's frame.
pub(crate) fn transform_face_motion(s: &Session, p: &Value) -> Result<(PointExpr, Dir, Option<PointExpr>, Option<Expr>)> {
    let cmd = "solid.transform_face";
    if p.get("translate").is_none() && p.get("angle").is_none() {
        return Err(bad(cmd, "give `translate`, `angle`, or both"));
    }
    let translate = point_param(s, p, "translate", cmd)?.unwrap_or_else(|| point_expr(Vec3::ZERO));
    let axis = Dir(p.get("axis").map(axis_dir_form).transpose().map_err(|why| bad(cmd, why))?.unwrap_or(Vec3::Z));
    let origin = point_param(s, p, "origin", cmd)?;
    let angle = p.get("angle").map(|_| req_expr(cmd, p, "angle")).transpose()?;
    if let Some(angle) = &angle {
        check_expr(s, angle, Kind::Angle, cmd, "angle")?;
    }
    Ok((translate, axis, origin, angle))
}

fn transform_face(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.transform_face";
    // Unlike Move/Copy this command must not silently ignore a copy, matrix or multi-body
    // request. Enforce its shape even when the session does not require contracts.
    if s.param_check != crate::schema::ParamCheck::Strict
        && let Some(issue) = crate::schema::Contract::check(&TRANSFORM_FACE_CONTRACT, p).into_iter().next()
    {
        return Err(bad(cmd, issue.message));
    }
    let (translate, rotate_axis, origin, angle) = transform_face_motion(s, p)?;
    let input = s.model.state();
    let pick = p.get("face").ok_or_else(|| bad(cmd, "`face` is required"))?;
    let owner = super::face::transform_face_owner(&input, pick, str_(p, "body"))?;
    // A nested constructor also receives component-local picks. Look up a named face in this
    // input state even when the enclosing command has no coordinate mapping of its own.
    let _local = crate::frames::local_geometry();
    let face = FacePick(super::face::face_ref(s, pick, Some(&owner.name), cmd)?);
    let body = BodyName(owner.definition_name().to_owned());
    add_feature_local(s, p, FeatureKind::TransformFace { face, body, translate, rotate_axis, origin, angle })
}

#[cfg(test)]
#[path = "patterns_tests.rs"]
mod patterns_tests;

#[cfg(test)]
#[path = "solid_move_copy_tests.rs"]
mod solid_move_copy_tests;

#[cfg(test)]
#[path = "move_in_sketch_tests.rs"]
mod move_in_sketch_tests;

#[cfg(test)]
#[path = "extrude_convention_tests.rs"]
mod extrude_convention_tests;

#[cfg(test)]
#[path = "extrude_profile_offset_tests.rs"]
mod extrude_profile_offset_tests;

/// A size or an angle a solid command may leave out, given as no number or expression (a number
/// past 1e9, `true`, a list), is refused naming it, as Extrude's `distance` is. Before, it was
/// read as left out: a taper of 1e10 extruded straight, a revolve angle of `true` turned a whole
/// turn, and a cylinder's radius of 1e10 "needs `radius` or `diameter`". Left out, null or blank
/// (a dialog's empty field), each still takes its default.
#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod optional_value_tests {
    use super::*;

    fn run(s: &mut Session, id: &str, p: Value) {
        if let Err(e) = s.execute(id, &p) {
            panic!("{id} {p}: {e}");
        }
    }

    /// Body Scale accepts factors between 1e-9 and 1e6. A positive factor outside them was told it
    /// "must be positive"; it is told the limits, as Sketch Scale tells it.
    #[test]
    fn a_body_scale_factor_out_of_range_is_named_as_out_of_range() {
        let mut s = Session::default();
        run(&mut s, "solid.box", solidcraft_derive::json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
        let made = s.doc.features.len();
        let mut refusal = |mut p: Value| {
            p["bodies"] = solidcraft_derive::json!(["A"]);
            let err = s.execute("solid.scale", &p).expect_err("refused").to_string();
            assert_eq!(s.doc.features.len(), made, "{p}: a refused Scale left a feature");
            err
        };
        for p in [
            solidcraft_derive::json!({"factor": 1e6}),
            solidcraft_derive::json!({"factor": 1e7}),
            solidcraft_derive::json!({"factor": 1e-10}),
            solidcraft_derive::json!({"factor": "1000 * 10000"}),
            solidcraft_derive::json!({"factors": [1, 1e8, 1]}),
        ] {
            let err = refusal(p.clone());
            assert!(err.contains("between 1e-9 and 1e6"), "{p}: {err}");
        }
        // Not a size problem: zero and a negative are still "positive", also beside a huge one.
        for p in [
            solidcraft_derive::json!({"factor": 0}),
            solidcraft_derive::json!({"factor": -2}),
            solidcraft_derive::json!({"factors": [1, 0, 1]}),
            solidcraft_derive::json!({"factors": [1e8, -1, 1]}),
        ] {
            let err = refusal(p.clone());
            assert!(err.contains("must be positive"), "{p}: {err}");
        }
    }

    fn rectangle(s: &mut Session, center: [f64; 2]) {
        run(s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
        run(s, "sketch.rectangle.center", json!({"center": center, "corner": [center[0] + 5.0, center[1] + 5.0]}));
        run(s, "sketch.line", json!({"points": [[0, 40], [30, 40]]}));
        run(s, "sketch.finish", json!({}));
    }

    #[test]
    fn a_value_given_that_is_no_number_is_refused_naming_it() {
        let profile = |s: &mut Session| rectangle(s, [0.0, 0.0]);
        let off_axis = |s: &mut Session| rectangle(s, [20.0, 0.0]);
        let cube = |s: &mut Session| run(s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "B"}));
        let nothing = |_: &mut Session| {};
        let both = |s: &mut Session| {
            profile(s);
            cube(s);
        };
        let axis = json!({"origin": [0, 0, 0], "dir": [0, 1, 0]});
        let cases: [(&dyn Fn(&mut Session), &str, Value, &[&str]); 11] = [
            (&profile, "solid.extrude", json!({"distance": 10}), &["taper", "distance2", "start_offset"]),
            (&profile, "solid.extrude", json!({"distance": 10, "distance2": 5}), &["taper2"]),
            (&off_axis, "solid.revolve", json!({"axis": axis}), &["angle", "angle2"]),
            (&cube, "solid.chamfer", json!({"edges": [[10, 0, 20]], "distance": 2}), &["distance2", "angle"]),
            (&cube, "solid.pattern.circular", json!({"bodies": ["B"], "axis": "Z", "count": 3}), &["angle"]),
            (&both, "solid.pattern.path", json!({"bodies": ["B"], "path_sketch": "Profile", "path": ["l5"], "count": 2}), &["spacing"]),
            (&profile, "solid.pipe", json!({"path_sketch": "Profile", "path": ["l5"], "diameter": 5}), &["wall"]),
            (&cube, "solid.bounding_solid", json!({}), &["margin"]),
            (&cube, "solid.scale", json!({"bodies": ["B"]}), &["factor"]),
            (&nothing, "solid.cylinder", json!({"height": 10}), &["radius", "diameter"]),
            (&nothing, "solid.cone", json!({"radius": 5, "height": 10}), &["radius"]),
        ];
        let mut wrong = Vec::new();
        for (setup, cmd, base, keys) in &cases {
            for key in *keys {
                for (given, want) in [
                    (json!(1e10), format!("`{key}` must be a number between -1e9 and 1e9")),
                    (json!(true), format!("`{key}` must be a number or an expression")),
                    (json!([]), format!("`{key}` must be a number or an expression")),
                ] {
                    let mut s = Session::default();
                    setup(&mut s);
                    let before = s.doc.features.len();
                    let mut p = base.clone();
                    p[*key] = given.clone();
                    match s.execute(cmd, &p) {
                        Ok(_) => wrong.push(format!("{cmd} {key}={given}: accepted")),
                        Err(e) if !e.to_string().contains(&want) => wrong.push(format!("{cmd} {key}={given}: {e}")),
                        Err(_) => assert_eq!(s.doc.features.len(), before, "{cmd} {key}={given}"),
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
        // Left out, null or blank, a value takes its default.
        for (key, given) in [("taper", json!(null)), ("taper", json!("")), ("distance2", json!(" ")), ("start_offset", json!(""))] {
            let mut s = Session::default();
            profile(&mut s);
            let mut p = json!({"distance": 10});
            p[key] = given.clone();
            run(&mut s, "solid.extrude", p);
        }
        let mut s = Session::default();
        off_axis(&mut s);
        run(&mut s, "solid.revolve", json!({"axis": axis, "angle": ""}));
    }
}

/// `model.edges` with `at` and `solid.fillet`/`solid.chamfer` with `after`: a body listed and a
/// blend added at an earlier place in the timeline, without moving the history marker, in one
/// undo step (#43316).
#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod after_feature_tests {
    use serde_json::{Value, json};

    use crate::Session;

    fn run(s: &mut Session, id: &str, p: &Value) -> Value {
        s.execute(id, p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
    }

    fn refused(s: &mut Session, id: &str, p: &Value) -> String {
        s.execute(id, p).map(|r| panic!("{id} {p}: made {r}")).unwrap_err().to_string()
    }

    fn order(s: &Session) -> Vec<String> {
        s.doc.features.iter().map(|f| f.name.clone()).collect()
    }

    /// The issue's design: a 40 × 30 × 20 block with a 10 mm boss joined on its top.
    fn block_and_boss() -> Session {
        let mut s = Session::default();
        run(&mut s, "solid.box", &json!({"length": 40, "width": 30, "height": 20, "name": "Base", "body_name": "Block"}));
        run(&mut s, "solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [25, 10, 20], "operation": "join", "name": "Boss"}));
        s
    }

    #[test]
    fn a_fillet_after_an_earlier_feature_goes_there_in_one_undo_step_and_the_edges_read_there() {
        let mut s = block_and_boss();
        // The block alone has 12 edges; with the boss joined on, 24.
        let edges = |s: &mut Session, p: Value| run(s, "model.edges", &p)["edges"].as_array().unwrap().len();
        assert_eq!(edges(&mut s, json!({"body": "Block"})), 24);
        assert_eq!(edges(&mut s, json!({"body": "Block", "at": "Base"})), 12);
        assert_eq!(edges(&mut s, json!({"body": "Block", "at": "Boss"})), 24);
        let faces = run(&mut s, "model.faces", &json!({"body": "Block", "at": "Base"}));
        assert_eq!(faces["faces"].as_array().unwrap().len(), 6, "{faces}");
        assert_eq!(s.doc.marker, None, "a read moves no marker");

        let undo = s.undo.len();
        let reply = run(&mut s, "solid.fillet", &json!({"edges": [[20, 0, 20]], "radius": 2, "after": "Base"}));
        assert_eq!(order(&s), ["Base", "Fillet1", "Boss"], "{reply}");
        assert_eq!(s.doc.marker, None);
        assert!(reply.get("broken").is_none(), "{reply}");
        assert_eq!(s.undo.len(), undo + 1, "one undo step");
        assert_eq!(s.undo.last().map(|step| step.label.as_str()), Some("Fillet"));
        // The block, the boss, less the round's corner along the 40 mm edge: (4 - π) × 40.
        let volume = solidcraft_kernel::measure(&s.world_state().unwrap().body("Block").unwrap().body).unwrap().volume;
        assert!((volume - (25_000.0 - (4.0 - std::f64::consts::PI) * 40.0)).abs() < 0.01, "{volume}");
        run(&mut s, "edit.undo", &json!({}));
        assert_eq!(order(&s), ["Base", "Boss"], "one Undo takes the fillet back");
        assert_eq!(s.doc.marker, None);

        // A rolled-back history: the marker stays after the same features.
        run(
            &mut s,
            "solid.box",
            &json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0], "operation": "new", "name": "Late", "body_name": "Other"}),
        );
        run(&mut s, "timeline.roll_to", &json!({"feature": "Boss"}));
        assert_eq!(s.doc.marker, Some(2));
        run(&mut s, "solid.chamfer", &json!({"edges": [[20, 0, 20]], "distance": 1, "after": "Base"}));
        assert_eq!(order(&s), ["Base", "Chamfer1", "Boss", "Late"]);
        assert_eq!(s.doc.marker, Some(3), "Base, Chamfer1 and Boss are built; Late stays rolled back");
        let e = refused(&mut s, "solid.fillet", &json!({"edges": [[20, 30, 20]], "radius": 1, "after": "Late"}));
        assert!(e.contains("Late is past the history marker"), "{e}");
        let e = refused(&mut s, "model.edges", &json!({"body": "Other", "at": "Late"}));
        assert!(e.contains("Late is past the history marker"), "{e}");
        run(&mut s, "timeline.roll_to", &json!({"position": "end"}));
        let e = refused(&mut s, "model.edges", &json!({"body": "Other", "at": "Boss"}));
        assert!(e.contains("no body `Other` after Boss"), "{e}");
        let e = refused(&mut s, "solid.fillet", &json!({"edges": [[20, 30, 20]], "radius": 1, "allow_errors": true}));
        assert!(e.contains("`allow_errors` goes with `after`"), "{e}");
    }

    #[test]
    fn a_fillet_after_an_earlier_feature_that_breaks_a_later_one_is_refused_unless_allowed() {
        let mut s = Session::default();
        run(&mut s, "solid.box", &json!({"length": 10, "width": 10, "height": 10, "name": "Base"}));
        run(&mut s, "solid.chamfer", &json!({"edges": [[10, 5, 10]], "distance": 1, "name": "Bevel"}));
        let (before, undo) = (s.doc.clone(), s.undo.len());
        // A round on the bevel's edge, put before the bevel, leaves the bevel no edge to cut.
        let round = json!({"edges": [[10, 5, 10]], "radius": 3, "after": "Base"});
        let e = refused(&mut s, "solid.fillet", &round);
        assert!(e.contains("adding it after Base breaks Bevel"), "{e}");
        assert_eq!(s.doc, before, "a refused fillet changes nothing");
        assert_eq!(s.undo.len(), undo, "and adds no undo step");
        let mut anyway = round.clone();
        anyway["allow_errors"] = json!(true);
        let reply = run(&mut s, "solid.fillet", &anyway);
        assert_eq!(order(&s), ["Base", "Fillet1", "Bevel"]);
        let broken = reply["broken"].as_array().unwrap();
        assert_eq!(broken.len(), 1, "{reply}");
        assert_eq!(broken[0]["feature"], "Bevel", "{reply}");
        run(&mut s, "edit.undo", &json!({}));
        assert_eq!(s.doc, before, "one Undo takes it back");
    }
}

/// `solid.fillet corner?: rolling|g2`: the default keeps the rolling ball's sphere corner, `g2`
/// sets the corner back and fills it with the G2 patch (`solidcraft_kernel::fillet_g2_corners`),
/// with `setbacks` naming its distance, and an unknown word is refused.
#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod corner_tests {
    use cad_geom::det::DetMath;
    use serde_json::{Value, json};

    use crate::Session;

    fn run(s: &mut Session, id: &str, p: &Value) -> Value {
        s.execute(id, p).unwrap_or_else(|e| panic!("{id}: {e}"))
    }

    /// A 20 mm box with its three edges at one corner, filleted by 4 with `corner`.
    fn cornered(corner: Option<&str>) -> (Session, Value) {
        let mut s = Session::default();
        run(&mut s, "solid.box", &json!({"length": 20, "width": 20, "height": 20, "body_name": "B"}));
        let mut p = json!({"edges": [[10, 0, 0], [0, 10, 0], [0, 0, 10]], "radius": 4});
        if let Some(c) = corner {
            p["corner"] = json!(c);
        }
        let reply = run(&mut s, "solid.fillet", &p);
        (s, reply)
    }

    #[test]
    fn the_default_corner_is_the_rolling_ball_and_g2_sets_it_back_for_its_patch() {
        let (default, reply) = cornered(None);
        assert_eq!(reply["warning"], json!(null), "{reply}");
        let (rolling, _) = cornered(Some("rolling"));
        let ball = default.world_state().unwrap().body("B").unwrap().body.clone();
        let same = rolling.world_state().unwrap().body("B").unwrap().body.clone();
        // `corner: rolling` is the default: the same body, to the last bit of its area.
        assert_eq!(solidcraft_kernel::measure(&ball).unwrap().area, solidcraft_kernel::measure(&same).unwrap().area);
        assert!(solidcraft_kernel::measure(&ball).unwrap().volume > 7000.0);
        // `corner: g2`: the corner set back (1.5 r by default, or as `setbacks` says) and filled
        // with the G2 patch: one closed solid of the box's faces, the rounds and the patch, a
        // little fuller than the ball's corner (its patch spans the setback, not the ball).
        let ball_volume = solidcraft_kernel::measure(&ball).unwrap().volume;
        for setbacks in [json!([]), json!([{"vertex": [0, 0, 0], "distance": 7}])] {
            let mut s = Session::default();
            run(&mut s, "solid.box", &json!({"length": 20, "width": 20, "height": 20, "body_name": "B"}));
            run(&mut s, "solid.fillet", &json!({"edges": [[10, 0, 0], [0, 10, 0], [0, 0, 10]], "radius": 4, "corner": "g2", "setbacks": setbacks}));
            let body = s.world_state().unwrap().body("B").unwrap().body.clone();
            assert!(body.validity().is_empty(), "{:?}", body.validity());
            let m = solidcraft_kernel::measure(&body).unwrap();
            eprintln!("corner g2, setbacks {setbacks}: {} faces, volume {:.4} (ball {:.4})", m.faces, m.volume, ball_volume);
            assert_eq!(m.faces, 10);
            assert!((m.volume - ball_volume).abs() < 1e-3 * ball_volume, "{} vs {}", m.volume, ball_volume);
        }
        let mut s = Session::default();
        run(&mut s, "solid.box", &json!({"length": 20, "width": 20, "height": 20, "body_name": "B"}));
        // An unknown word, and a style the G2 corner has no patch for, are refused as parameters.
        assert!(s.execute("solid.fillet", &json!({"edges": [[10, 0, 0]], "radius": 4, "corner": "round"})).is_err());
        assert!(s.execute("solid.fillet", &json!({"edges": [[10, 0, 0]], "radius": 4, "corner": "g2", "type": "chord"})).is_err());
        assert!(s.execute("solid.fillet", &json!({"edges": [[10, 0, 0]], "radius": 4, "corner": "g2", "fit": "reduce"})).is_err());
        // A corner where convex and concave rounds meet (the top of a notch's inner edge, two
        // convex rounds and the concave one) is refused, the message naming it and why.
        let mut s = Session::default();
        run(&mut s, "solid.box", &json!({"length": 60, "width": 40, "height": 20, "body_name": "B"}));
        run(&mut s, "solid.box", &json!({"corner": [40, 20, 10], "length": 30, "width": 30, "height": 20, "body_name": "N"}));
        run(&mut s, "solid.combine", &json!({"target": "B", "tools": ["N"], "operation": "cut"}));
        let mixed = json!({"edges": [[40, 20, 15], [50, 20, 20], [40, 30, 20]], "radius": 3, "corner": "g2"});
        let err = s.execute("solid.fillet", &mixed).unwrap_err().to_string();
        eprintln!("mixed corner g2: {err}");
        assert!(err.contains("not supported yet") && err.contains("(40.000, 20.000, 20.000)") && err.contains("all convex or all concave"), "{err}");
    }

    #[cfg(feature = "solidcore")]
    /// `solid.fillet overflow?: keep_edges|roll_past` (#30466): the top front edge of a 40 x 30 x 10
    /// box (y = 0, z = 10) rounded r 15, bigger than the 10 mm front face. In the section (y, z):
    /// - keep_edges, a new fillet's default: the ball is tangent to the top and passes through
    ///   the bottom edge (0, 0), its centre (xc, -5), xc = sqrt(r² - (r - 10)²); the section loses
    ///   `r xc - ∫₀^xc sqrt(r² - u²) du`, and the bottom edge stays at y = 0;
    /// - roll_past, as fillets were built before the option: the ball is tangent to the top and
    ///   to the front continued below the box, its centre (r, -5), and crosses the bottom at
    ///   xm = r - sqrt(r² - (r - 10)²); the section loses `10 xm + r (r - xm) - ∫₀^(r-xm) sqrt(r² - u²) du`.
    ///
    /// Each over the edge's 40. Every save writes the field, a new fillet's `keep_edges` too, and
    /// a design saved without it (as every design before the option) rebuilds rolling past, the
    /// same body bit for bit as `roll_past` asked; an unknown overflow is refused as a parameter.
    #[test]
    fn a_new_fillet_keeps_the_edge_past_a_short_face_and_an_old_one_rolls_past() {
        let r: f64 = 15.0;
        let q = |u: f64| (u * (r * r - u * u).sqrt() + r * r * (u / r).det_asin()) / 2.0;
        let xc = (r * r - (r - 10.0) * (r - 10.0)).sqrt();
        let keep = 12000.0 - 40.0 * (r * xc - q(xc));
        let xm = r - xc;
        let roll = 12000.0 - 40.0 * (10.0 * xm + r * (r - xm) - q(r - xm));
        let filleted = |overflow: Option<&str>| {
            let mut s = Session::default();
            run(&mut s, "solid.box", &json!({"length": 40, "width": 30, "height": 10, "body_name": "B"}));
            let mut p = json!({"edges": [[20, 0, 10]], "radius": r});
            if let Some(o) = overflow {
                p["overflow"] = json!(o);
            }
            run(&mut s, "solid.fillet", &p);
            s
        };
        let measured = |s: &Session| {
            let body = s.world_state().unwrap().body("B").unwrap().body.clone();
            assert!(body.validity().is_empty(), "{:?}", body.validity());
            (solidcraft_kernel::measure(&body).unwrap(), body)
        };
        let near = |v: f64, want: f64| (v - want).abs() < 1e-9 * want;
        let new = filleted(None);
        let (kept, _) = measured(&new);
        assert!(near(kept.volume, keep), "{} vs keep_edges {keep}", kept.volume);
        assert!(kept.bbox.min.y.abs() < 1e-9, "the bottom edge stays at y = 0");
        let rolled = filleted(Some("roll_past"));
        let (past, past_body) = measured(&rolled);
        assert!(near(past.volume, roll), "{} vs roll_past {roll}", past.volume);
        assert!((past.bbox.min.y - xm).abs() < 1e-9, "the bottom edge moves in to {xm}");
        assert_eq!(kept.faces, 6);
        assert_eq!(past.faces, 6);
        // Every save writes the field, whatever its value.
        let saved = new.doc.to_json();
        assert!(saved.contains("\"overflow\": \"keep_edges\""), "{saved}");
        assert!(rolled.doc.to_json().contains("\"overflow\": \"roll_past\""));
        // A design saved before the option, without the field: it rolls past, bit for bit.
        fn without_overflow(v: &mut Value) {
            match v {
                Value::Object(m) => {
                    m.remove("overflow");
                    m.values_mut().for_each(without_overflow);
                }
                Value::Array(a) => a.iter_mut().for_each(without_overflow),
                _ => {}
            }
        }
        let mut old: Value = serde_json::from_str(&saved).unwrap();
        without_overflow(&mut old);
        let old = old.to_string();
        assert!(!old.contains("\"overflow\""), "{old}");
        let reopened = Session::new(solidcraft_doc::Document::from_json(&old).unwrap());
        let (legacy, legacy_body) = measured(&reopened);
        assert_eq!(legacy.volume.to_bits(), past.volume.to_bits());
        assert_eq!(legacy_body.record(), past_body.record());
        assert!(reopened.doc.to_json().contains("\"overflow\": \"roll_past\""), "saved again, it states its choice");
        let e = filleted(None).execute("solid.fillet", &json!({"edges": [[0, 15, 10]], "radius": 2, "overflow": "keep"})).unwrap_err().to_string();
        assert!(e.contains("unknown overflow `keep` (keep_edges or roll_past)"), "{e}");
    }

    /// A design saved before `overflow` (no field) whose fillet is moved by an Offset Face: the
    /// 40 x 30 x 10 box's top front edge rounded r 8 (it fits the 10 mm front), then the top
    /// offset by -4. The offset rolls the round again, now bigger than the 6 mm front, and it
    /// rolls past, as before #30466: the 40 x 30 x 6 box less
    /// `6 xm + r (r - xm) - ∫₀^(r-xm) sqrt(r² - u²) du`, xm = r - sqrt(r² - (r - 6)²), over 40.
    #[test]
    fn an_old_design_s_fillet_moved_by_an_offset_face_rolls_past() {
        let r: f64 = 8.0;
        let q = |u: f64| (u * (r * r - u * u).sqrt() + r * r * (u / r).det_asin()) / 2.0;
        let xm = r - (r * r - (r - 6.0) * (r - 6.0)).sqrt();
        let want = 7200.0 - 40.0 * (6.0 * xm + r * (r - xm) - q(r - xm));
        let mut s = Session::default();
        run(&mut s, "solid.box", &json!({"length": 40, "width": 30, "height": 10, "body_name": "B"}));
        run(&mut s, "solid.fillet", &json!({"edges": [[20, 0, 10]], "radius": r}));
        run(&mut s, "solid.offset_face", &json!({"faces": [[30, 25, 10]], "distance": -4}));
        fn without_overflow(v: &mut Value) {
            match v {
                Value::Object(m) => {
                    m.remove("overflow");
                    m.values_mut().for_each(without_overflow);
                }
                Value::Array(a) => a.iter_mut().for_each(without_overflow),
                _ => {}
            }
        }
        let mut old: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        without_overflow(&mut old);
        let reopened = Session::new(solidcraft_doc::Document::from_json(&old.to_string()).unwrap());
        let body = reopened.world_state().unwrap().body("B").unwrap().body.clone();
        assert!(body.validity().is_empty(), "{:?}", body.validity());
        let m = solidcraft_kernel::measure(&body).unwrap();
        assert!((m.volume - want).abs() < 1e-9 * want, "{} vs roll_past {want}", m.volume);
        assert!((m.bbox.min.y - xm).abs() < 1e-9, "the bottom edge moves in to {xm}");
    }

    /// The volume a 40 mm long top edge loses to a round of `r` = 8 that rolls past a 6 mm wall,
    /// and how far in the wall's bottom edge moves. The ball's centre is `(r, 6 - r)` and it
    /// crosses the wall's bottom at `xm = r - xc`, `xc = sqrt(r² - (r - 6)²)`: the section loses
    /// `6 xm + r (r - xm) - ∫₀^(r-xm) sqrt(r² - u²) du`.
    fn lost_to_r8_on_a_6_mm_wall() -> (f64, f64) {
        let r: f64 = 8.0;
        let q = |u: f64| (u * (r * r - u * u).sqrt() + r * r * (u / r).det_asin()) / 2.0;
        let xc = (r * r - (r - 6.0) * (r - 6.0)).sqrt();
        let xm = r - xc;
        (40.0 * (6.0 * xm + r * (r - xm) - q(r - xm)), xm)
    }

    /// A round that an Offset Face makes bigger than the face beside it is rolled again past the far
    /// edge, also where it was made keeping edges (#30685 asks for the edge to be kept): the 40 x 30
    /// x 10 box's top front edge rounded r 8, saved and opened, then the top offset by -4. Two such
    /// rounds, on the front and the back, each roll past their own edge.
    #[test]
    #[cfg(feature = "solidcore")]
    fn an_offset_face_rolls_a_keep_edges_round_again_past_the_edge() {
        let (past, xm) = lost_to_r8_on_a_6_mm_wall();
        let dir = tempfile::tempdir().unwrap();
        let offset = json!({"faces": [[20, 20, 10]], "distance": -4});
        for overflow in ["keep_edges", "roll_past"] {
            let mut s = Session::default();
            run(&mut s, "solid.box", &json!({"length": 40, "width": 30, "height": 10, "body_name": "B"}));
            run(&mut s, "solid.fillet", &json!({"edges": [[20, 0, 10]], "radius": 8, "overflow": overflow}));
            let path = dir.path().join(format!("{overflow}.sc"));
            run(&mut s, "file.save_as", &json!({"path": path}));
            let mut opened = Session::default();
            run(&mut opened, "doc.open", &json!({"path": path}));
            run(&mut opened, "solid.offset_face", &offset);
            let body = opened.world_state().unwrap().body("B").unwrap().body.clone();
            assert!(body.validity().is_empty(), "{:?}", body.validity());
            let m = solidcraft_kernel::measure(&body).unwrap();
            let want = 7200.0 - past;
            assert!((m.volume - want).abs() < 1e-9 * want, "{overflow}: {} vs {want}", m.volume);
            assert!((m.bbox.min.y - xm).abs() < 1e-9, "{overflow}: the bottom edge is at y = {xm}");
            assert_eq!(m.faces, 6, "{overflow}");
        }
        let mut s = Session::default();
        run(&mut s, "solid.box", &json!({"length": 40, "width": 30, "height": 10, "body_name": "B"}));
        run(&mut s, "solid.fillet", &json!({"edges": [[20, 0, 10]], "radius": 8}));
        run(&mut s, "solid.fillet", &json!({"edges": [[20, 30, 10]], "radius": 8}));
        run(&mut s, "solid.offset_face", &offset);
        let body = s.world_state().unwrap().body("B").unwrap().body.clone();
        assert!(body.validity().is_empty(), "{:?}", body.validity());
        let m = solidcraft_kernel::measure(&body).unwrap();
        let want = 7200.0 - 2.0 * past;
        assert!((m.volume - want).abs() < 1e-9 * want, "two rounds: {} vs {want}", m.volume);
    }

    /// SolidCraft 0.70.0 saved `offset-face-past-a-keep-edges-round-0.70.0.sc`: the box and round
    /// above (keeping edges), then the top offset by -4, which rolled the round past the bottom
    /// edge. This build does the same: opened and rebuilt, the design is as saved, with no notice.
    #[test]
    #[cfg(feature = "solidcore")]
    fn an_offset_keep_edges_round_saved_by_0_70_0_opens_as_saved() {
        let (past, _) = lost_to_r8_on_a_6_mm_wall();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-face-past-a-keep-edges-round-0.70.0.sc");
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", &json!({"path": path}));
        let volume = |s: &mut Session| run(s, "inspect.measure", &json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        let saved = volume(&mut s);
        assert!((saved - (7200.0 - past)).abs() < 1e-6, "shown as 0.70.0 saved it: {saved}");
        let said = s.settle_recheck(true).join(" ");
        assert!(!said.contains("came out differently"), "{said}");
        assert!((volume(&mut s) - saved).abs() < 1e-6, "as saved");
    }

    #[cfg(feature = "solidcore")]
    /// `solid.fillet turn?: auto|mitre|swept` on the four base edges of a 10 x 10 x 5 boss on a
    /// 40 x 30 x 10 plate, r 1: at each upright boss edge the two rounds turn round it. Each base
    /// edge gains the spandrel A = (1 - π/4) r² along its 10, and the corners the rounds' part
    /// beyond both walls, whose section's first moment about the upright edge is
    /// M = (5/6 - π/4) r³: mitred, 8 M; swept, that section revolved a quarter turn at each corner,
    /// 2π M, the corner's face the horn torus of radii r, r about the upright edge, centred r above
    /// the plate. The default, auto, mitres every turn the mitre builds, so it is the mitred body
    /// (T-4834); swept sweeps every turn the swept turn builds: these four concave rounds turn
    /// round convex upright edges, so it is the swept body. The turn is saved (a mitred one
    /// writes none); an unknown turn is refused as a parameter. Swept takes every option the
    /// mitre takes (a chord round, built mitred, does as the mitre does), and along a pocket's
    /// floor, its upright edges concave,
    /// where no ball turns, it mitres: the mitre's closed form 11000 + 60 A - 8 M of
    /// [`the_default_turn_mitres_where_no_ball_turns_and_at_per_edge_radii`].
    #[test]
    fn rounds_turning_round_a_boss_edge_are_mitred_or_swept() {
        use solidcraft_kernel::api::eval::SurfaceEval as _;
        use std::f64::consts::PI;
        const BASE: [[f64; 3]; 4] = [[20.0, 10.0, 10.0], [25.0, 15.0, 10.0], [20.0, 20.0, 10.0], [15.0, 15.0, 10.0]];
        let boss = || {
            let mut s = Session::default();
            run(&mut s, "solid.box", &json!({"length": 40, "width": 30, "height": 10, "body_name": "B"}));
            run(&mut s, "solid.box", &json!({"corner": [15, 10, 10], "length": 10, "width": 10, "height": 5, "operation": "join"}));
            s
        };
        let turned = |turn: Option<&str>| {
            let mut s = boss();
            let mut p = json!({"edges": BASE, "radius": 1});
            if let Some(t) = turn {
                p["turn"] = json!(t);
            }
            let reply = run(&mut s, "solid.fillet", &p);
            assert_eq!(reply["warning"], json!(null), "{reply}");
            let body = s.world_state().unwrap().body("B").unwrap().body.clone();
            assert!(body.validity().is_empty(), "{:?}", body.validity());
            (s, solidcraft_kernel::measure(&body).unwrap(), body)
        };
        let (defaulted, auto, _) = turned(None);
        let (mitred, mitre, _) = turned(Some("mitre"));
        let (swept_session, swept, body) = turned(Some("swept"));
        eprintln!("mitre: {} faces, {:.9}; swept: {} faces, {:.9}", mitre.faces, mitre.volume, swept.faces, swept.volume);
        let r: f64 = 1.0;
        let (a, m) = ((1.0 - PI / 4.0) * r * r, (5.0 / 6.0 - PI / 4.0) * r * r * r);
        let near = |v: f64, want: f64| (v - want).abs() < 1e-9 * want;
        assert!(near(mitre.volume, 12500.0 + 40.0 * a + 8.0 * m), "{}", mitre.volume);
        assert!(near(swept.volume, 12500.0 + 40.0 * a + 2.0 * PI * m), "{}", swept.volume);
        assert_eq!(auto.volume.to_bits(), mitre.volume.to_bits(), "the default mitres every turn here");
        assert_eq!((mitre.faces, swept.faces, auto.faces), (15, 19, 15));
        // The four corner faces (the record's torus is a ring torus, so a horn torus is its exact
        // rational form): every point on the horn torus about its upright edge.
        let mut corners = 0;
        for f in &body.record().faces {
            if !matches!(f.surface, solidcraft_kernel::api::record::brep::Surface::RationalSpline { .. }) {
                continue;
            }
            corners += 1;
            let eval = solidcraft_kernel::record_surface(&f.surface).unwrap();
            let [[u0, u1], [v0, v1]] = f.domain;
            for i in 0..=4 {
                for j in 0..=4 {
                    let p = eval.point([u0 + (u1 - u0) * f64::from(i) / 4.0, v0 + (v1 - v0) * f64::from(j) / 4.0]).unwrap();
                    let (cx, cy) = (if p.x < 20.0 { 15.0 } else { 25.0 }, if p.y < 15.0 { 10.0 } else { 20.0 });
                    let rho = (p.x - cx).det_hypot(p.y - cy);
                    let off = ((rho - r).det_powi(2) + (p.z - 10.0 - r).det_powi(2)).sqrt() - r;
                    assert!(off.abs() < 1e-9, "{p:?} is {off} off the horn torus");
                }
            }
        }
        assert_eq!(corners, 4);
        assert!(!mitred.doc.to_json().contains("\"turn\""));
        assert!(defaulted.doc.to_json().contains("\"turn\": \"auto\""));
        assert!(swept_session.doc.to_json().contains("\"turn\": \"swept\""));
        let mut s = boss();
        let e = s.execute("solid.fillet", &json!({"edges": BASE, "radius": 1, "turn": "round"})).unwrap_err().to_string();
        assert!(e.contains("unknown turn `round` (auto, mitre or swept)"), "{e}");
        // A chord round is built mitred whatever its turn: swept is no longer refused for it,
        // and gives what the mitre gives.
        let chord = |turn: &str| {
            boss().execute("solid.fillet", &json!({"edges": BASE, "radius": 1, "turn": turn, "type": "chord"})).map(|_| ()).map_err(|e| e.to_string())
        };
        assert_eq!(chord("swept"), chord("mitre"));
        // A pocket 5 deep in the plate, its floor's edges rounded: the rounds meet at its concave
        // upright edges.
        let mut s = Session::default();
        run(&mut s, "solid.box", &json!({"length": 40, "width": 30, "height": 10, "body_name": "P"}));
        run(&mut s, "solid.box", &json!({"corner": [10, 10, 5], "length": 20, "width": 10, "height": 6, "operation": "cut"}));
        let rim = json!([[20, 10, 5], [30, 15, 5], [20, 20, 5], [10, 15, 5]]);
        let reply = run(&mut s, "solid.fillet", &json!({"edges": rim, "radius": 1, "turn": "swept"}));
        assert_eq!(reply["warning"], json!(null), "{reply}");
        let body = s.world_state().unwrap().body("P").unwrap().body.clone();
        assert!(body.validity().is_empty(), "{:?}", body.validity());
        let v = solidcraft_kernel::measure(&body).unwrap().volume;
        assert!(near(v, 11000.0 + 60.0 * a - 8.0 * m), "swept along a pocket's floor mitres: {v}");
    }

    /// The default turn never refuses a fillet the mitre builds. Along a pocket's floor the
    /// rounds meet at its concave upright edges, where no ball turns (`turn: swept` mitres them too
    /// there): the default mitres them, the mitre's closed form 11000 + 60 A - 8 M (A and M as in
    /// [`rounds_turning_round_a_boss_edge_are_mitred_or_swept`], the floor's rounds adding
    /// material). A fillet at per-edge radii, which builds only mitred, is mitred by default and
    /// writes no `turn`.
    #[test]
    fn the_default_turn_mitres_where_no_ball_turns_and_at_per_edge_radii() {
        use std::f64::consts::PI;
        let mut s = Session::default();
        run(&mut s, "solid.box", &json!({"length": 40, "width": 30, "height": 10, "body_name": "P"}));
        run(&mut s, "solid.box", &json!({"corner": [10, 10, 5], "length": 20, "width": 10, "height": 6, "operation": "cut"}));
        let rim = json!([[20, 10, 5], [30, 15, 5], [20, 20, 5], [10, 15, 5]]);
        let reply = run(&mut s, "solid.fillet", &json!({"edges": rim, "radius": 1}));
        assert_eq!(reply["warning"], json!(null), "{reply}");
        let body = s.world_state().unwrap().body("P").unwrap().body.clone();
        assert!(body.validity().is_empty(), "{:?}", body.validity());
        let (a, m) = (1.0 - PI / 4.0, 5.0 / 6.0 - PI / 4.0);
        let v = solidcraft_kernel::measure(&body).unwrap().volume;
        let want = 11000.0 + 60.0 * a - 8.0 * m;
        assert!((v - want).abs() < 1e-9 * want, "{v} against {want}");
        assert!(s.doc.to_json().contains("\"turn\": \"auto\""));
        let mut s = Session::default();
        run(&mut s, "solid.box", &json!({"length": 40, "width": 30, "height": 10, "body_name": "B"}));
        run(&mut s, "solid.fillet", &json!({"edges": [[20, 0, 10], [20, 30, 10]], "radius": 1, "edge_radii": [1, 3], "tangent_chain": false}));
        assert!(!s.doc.to_json().contains("\"turn\""));
    }

    /// The surface types of `body`'s faces, counted (`model.faces`' `surface_type`).
    fn face_types(s: &mut Session, body: &str) -> std::collections::BTreeMap<String, usize> {
        let faces = run(s, "model.faces", &json!({"body": body}));
        let mut count = std::collections::BTreeMap::new();
        for f in faces["faces"].as_array().unwrap() {
            *count.entry(f["surface_type"].as_str().unwrap().to_owned()).or_default() += 1;
        }
        count
    }

    /// The edges of `body` where two rounds meet in a mitre at a corner of the rim's outline
    /// `[0, l] x [0, w]`: edges near a corner whose start, middle and end all lie in the plane at
    /// 45° through that corner's upright edge (|x - cx| = |y - cy|), each to 1e-9 mm.
    fn mitres(s: &mut Session, body: &str, l: f64, w: f64, top: f64) -> usize {
        let edges = run(s, "model.edges", &json!({"body": body}));
        let point = |v: &Value| [v[0].as_f64().unwrap(), v[1].as_f64().unwrap(), v[2].as_f64().unwrap()];
        let mut found = 0;
        for e in edges["edges"].as_array().unwrap() {
            let (a, m, b) = (point(&e["start"]), point(&e["mid"]), point(&e["end"]));
            if (m[2] - top).abs() > 5.0 || (a[0] - b[0]).abs() < 1e-9 || (a[1] - b[1]).abs() < 1e-9 {
                continue;
            }
            for (cx, cy) in [(0.0, 0.0), (l, 0.0), (0.0, w), (l, w)] {
                let on = |p: [f64; 3]| ((p[0] - cx).abs() - (p[1] - cy).abs()).abs() < 1e-9 && (p[0] - cx).abs() < 12.0;
                if on(a) && on(m) && on(b) {
                    found += 1;
                }
            }
        }
        found
    }

    /// T-4834: rounds all round a rim turn in a mitre by default, at the outside corners and at
    /// the inside ones, where the rounds turn round the rim's concave upright edges. On a
    /// 100 x 60 x 30 box shelled with its top removed (walls 2 and 3), a square tube (a box less
    /// one 4 smaller, walls 2), and the box alone, every top edge rounded r 1: each round takes the
    /// spandrel A = (1 - π/4) r² over its run between the mitre planes, the planes at 45° through
    /// the outline's corners. A mitred prism's volume is its section's area times the length of
    /// its centroid line, which lies c = (10 - 3π) r / (3 (4 - π)) in from the edge: each outside
    /// run is 2c shorter than its edge and each inside run 2c longer, so a rim loses
    /// A (P_out + P_in), its two perimeters, and the box alone A (P - 8c) = 320 A - (2/3)(10 - 3π) r³.
    /// No face is a torus, and the 8 (4 on the box) mitre edges lie on those planes. Swept rounds
    /// the inside turns instead: 4 tori, never refused.
    #[test]
    fn rim_rounds_mitre_at_inside_and_outside_corners_by_default() {
        use std::f64::consts::PI;
        let a = 1.0 - PI / 4.0;
        let top_edges = |w: f64| {
            json!([[50, 0, 30], [50, 60, 30], [0, 30, 30], [100, 30, 30], [50, w, 30], [50, 60.0 - w, 30], [w, 30, 30], [100.0 - w, 30, 30]])
        };
        let build = |shape: &str, w: f64, turn: Option<&str>| {
            let mut s = Session::default();
            run(&mut s, "solid.box", &json!({"length": 100, "width": 60, "height": 30, "corner": [0, 0, 0], "body_name": "T"}));
            let edges = match shape {
                "tray" => {
                    run(&mut s, "solid.shell", &json!({"faces": [[50, 30, 30]], "thickness": w}));
                    top_edges(w)
                }
                "tube" => {
                    let inner = json!({"corner": [w, w, -5], "length": 100.0 - 2.0 * w, "width": 60.0 - 2.0 * w, "height": 40, "operation": "cut"});
                    run(&mut s, "solid.box", &inner);
                    top_edges(w)
                }
                _ => json!([[50, 0, 30], [50, 60, 30], [0, 30, 30], [100, 30, 30]]),
            };
            let mut p = json!({"edges": edges, "radius": 1});
            if let Some(t) = turn {
                p["turn"] = json!(t);
            }
            let reply = run(&mut s, "solid.fillet", &p);
            assert_eq!(reply["warning"], json!(null), "{reply}");
            let body = s.world_state().unwrap().body("T").unwrap().body.clone();
            assert!(body.validity().is_empty(), "{shape} {w}: {:?}", body.validity());
            let volume = solidcraft_kernel::measure(&body).unwrap().volume;
            (s, volume)
        };
        let near = |v: f64, want: f64| (v - want).abs() < 1e-9 * want;
        for (shape, w) in [("tray", 2.0), ("tray", 3.0), ("tube", 2.0)] {
            let (mut s, v) = build(shape, w, None);
            let inside = (100.0 - 2.0 * w) * (60.0 - 2.0 * w);
            let v0 = if shape == "tray" { 180_000.0 - inside * (30.0 - w) } else { 30.0 * (6000.0 - inside) };
            let rims = 320.0 + 2.0 * (100.0 - 2.0 * w + 60.0 - 2.0 * w);
            assert!(near(v, v0 - a * rims), "{shape} {w}: {v} against {}", v0 - a * rims);
            let types = face_types(&mut s, "T");
            assert_eq!(types.get("torus"), None, "{shape} {w}: {types:?}");
            assert_eq!(types.get("cylinder"), Some(&8), "{shape} {w}: {types:?}");
            assert_eq!(mitres(&mut s, "T", 100.0, 60.0, 30.0), 8, "{shape} {w}");
            assert!(s.doc.to_json().contains("\"turn\": \"auto\""));
            // Mitre is the same body.
            let (_, mitred) = build(shape, w, Some("mitre"));
            assert_eq!(v.to_bits(), mitred.to_bits(), "{shape} {w}");
            // Swept rounds the 4 inside turns, and mitres the outside ones it cannot sweep.
            let (mut swept, sv) = build(shape, w, Some("swept"));
            assert!(sv > v, "{shape} {w}: the rounded inside corners take off less: {sv} against {v}");
            assert_eq!(face_types(&mut swept, "T").get("torus"), Some(&4), "{shape} {w}");
            assert_eq!(mitres(&mut swept, "T", 100.0, 60.0, 30.0), 4, "{shape} {w}");
        }
        let (mut s, v) = build("box", 0.0, None);
        let want = 180_000.0 - 320.0 * a + 2.0 / 3.0 * (10.0 - 3.0 * PI);
        assert!(near(v, want), "box: {v} against {want}");
        assert_eq!(face_types(&mut s, "T").get("torus"), None);
        assert_eq!(mitres(&mut s, "T", 100.0, 60.0, 30.0), 4);
    }

    /// T-4834's design, saved by SolidCraft 0.56.0: a 100 x 100 x 50 square tube (walls 10), its
    /// top face's edges rounded r 5 with that release's `turn: auto` and its bottom face's with
    /// the mitre. It opens with the top fillet's turn as `swept`, the turn `auto` was, and so
    /// rebuilds as it did: 4 tori at the top's inside corners, its outside corners and the bottom
    /// mitred; the same body, to 1e-9 of its volume, as the tube built afresh with `turn: swept`
    /// on top. Built afresh with the default turn on top, it mitres every corner: the tube's
    /// 50 (100² - 80²) less A r² (400 + 320) for each of the two rims (A as in
    /// [`rim_rounds_mitre_at_inside_and_outside_corners_by_default`]), no torus.
    #[test]
    fn a_tube_saved_with_the_old_auto_turn_keeps_its_swept_corners() {
        use std::f64::consts::PI;
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-tube-rim-auto-0.56.0.sc");
        let mut old = Session::default();
        run(&mut old, "doc.open", &json!({"path": path.to_string_lossy()}));
        assert!(old.model.results.iter().all(|r| r.error.is_none()), "{:?}", old.model.results);
        let turns: Vec<_> = old
            .doc
            .features
            .iter()
            .filter_map(|f| match &f.kind {
                solidcraft_doc::FeatureKind::Fillet { turn, .. } => Some((f.name.clone(), *turn)),
                _ => None,
            })
            .collect();
        assert_eq!(turns, [("Fillet2".to_owned(), solidcraft_doc::FilletTurn::Swept), ("Fillet3".to_owned(), solidcraft_doc::FilletTurn::Mitre)]);
        let saved = old.world_state().unwrap().body("Body2").unwrap().body.clone();
        assert!(saved.validity().is_empty(), "{:?}", saved.validity());
        let saved_volume = solidcraft_kernel::measure(&saved).unwrap().volume;
        let types = face_types(&mut old, "Body2");
        assert_eq!((types.get("torus"), types.get("cylinder"), types.get("plane")), (Some(&4), Some(&16), Some(&12)), "{types:?}");
        let tube = |top: Option<&str>| {
            let mut s = Session::default();
            run(&mut s, "solid.box", &json!({"length": 100, "width": 100, "height": 50, "corner": [0, 0, 0], "body_name": "Body2"}));
            run(&mut s, "solid.box", &json!({"corner": [10, 10, -5], "length": 80, "width": 80, "height": 60, "operation": "cut"}));
            let rim = |z: f64| json!([[50, 0, z], [50, 100, z], [0, 50, z], [100, 50, z], [50, 10, z], [50, 90, z], [10, 50, z], [90, 50, z]]);
            let mut p = json!({"edges": rim(50.0), "radius": 5});
            if let Some(t) = top {
                p["turn"] = json!(t);
            }
            run(&mut s, "solid.fillet", &p);
            run(&mut s, "solid.fillet", &json!({"edges": rim(0.0), "radius": 5, "turn": "mitre"}));
            let body = s.world_state().unwrap().body("Body2").unwrap().body.clone();
            assert!(body.validity().is_empty(), "{:?}", body.validity());
            let v = solidcraft_kernel::measure(&body).unwrap().volume;
            (s, v)
        };
        let (_, swept) = tube(Some("swept"));
        assert!((swept - saved_volume).abs() < 1e-9 * saved_volume, "{swept} against the saved design's {saved_volume}");
        let (mut fresh, mitred) = tube(None);
        let want = 50.0 * (100.0f64.det_powi(2) - 80.0f64.det_powi(2)) - 2.0 * (1.0 - PI / 4.0) * 25.0 * 720.0;
        assert!((mitred - want).abs() < 1e-9 * want, "{mitred} against {want}");
        assert_eq!(face_types(&mut fresh, "Body2").get("torus"), None);
        assert_eq!(mitres(&mut fresh, "Body2", 100.0, 100.0, 50.0), 8);
    }

    /// The default never refuses a fillet the swept turn builds. The boss of
    /// [`rounds_turning_round_a_boss_edge_are_mitred_or_swept`], its base rounded r 2, with a
    /// 5 x 5 x 2 notch cut into the plate on the diagonal of the boss's corner at (15, 10), the
    /// notch's corner 1.6 from it along each axis: the mitre's foot there is the square 2 x 2
    /// beside the corner, which the notch's corner reaches into, so the mitre is not built; the
    /// swept turn's foot is the quarter disc of radius 2, 2.263 from the notch, and builds. The
    /// default falls back to the swept turns: the plate and boss less the notch, 12500 - 50, plus
    /// 40 A + 2π M (A and M at r 2), the same body as `turn: swept`.
    #[test]
    fn the_default_sweeps_a_turn_the_mitre_cannot_build() {
        use std::f64::consts::PI;
        let notched = |turn: Option<&str>| {
            let mut s = Session::default();
            run(&mut s, "solid.box", &json!({"length": 40, "width": 30, "height": 10, "body_name": "B"}));
            run(&mut s, "solid.box", &json!({"corner": [15, 10, 10], "length": 10, "width": 10, "height": 5, "operation": "join"}));
            run(&mut s, "solid.box", &json!({"corner": [8.4, 3.4, 8], "length": 5, "width": 5, "height": 3, "operation": "cut"}));
            let mut p = json!({"edges": [[20, 10, 10], [25, 15, 10], [20, 20, 10], [15, 15, 10]], "radius": 2});
            if let Some(t) = turn {
                p["turn"] = json!(t);
            }
            s.execute("solid.fillet", &p).map(|_| solidcraft_kernel::measure(&s.world_state().unwrap().body("B").unwrap().body).unwrap().volume)
        };
        assert!(notched(Some("mitre")).is_err(), "the mitre is not built beside the notch");
        let v = notched(None).unwrap();
        let (a, m) = (4.0 * (1.0 - PI / 4.0), 8.0 * (5.0 / 6.0 - PI / 4.0));
        let want = 12450.0 + 40.0 * a + 2.0 * PI * m;
        assert!((v - want).abs() < 1e-9 * want, "{v} against {want}");
        assert_eq!(v.to_bits(), notched(Some("swept")).unwrap().to_bits());
    }

    /// A corner where three rounded edges meet is the rolling ball's, whatever the turn: the
    /// default and `turn: mitre` give the same body, one sphere face filling the corner.
    #[test]
    fn three_rounds_at_a_corner_still_meet_in_the_balls_sphere() {
        let three = |turn: Option<&str>| {
            let mut s = Session::default();
            run(&mut s, "solid.box", &json!({"length": 20, "width": 20, "height": 20, "body_name": "B"}));
            let mut p = json!({"edges": [[10, 0, 0], [0, 10, 0], [0, 0, 10]], "radius": 4});
            if let Some(t) = turn {
                p["turn"] = json!(t);
            }
            run(&mut s, "solid.fillet", &p);
            let v = solidcraft_kernel::measure(&s.world_state().unwrap().body("B").unwrap().body).unwrap().volume;
            (face_types(&mut s, "B"), v)
        };
        let (types, v) = three(None);
        assert_eq!((types.get("sphere"), types.get("cylinder"), types.get("torus")), (Some(&1), Some(&3), None), "{types:?}");
        assert_eq!(v.to_bits(), three(Some("mitre")).1.to_bits());
    }

    /// `solid.chamfer edge_distances: [d, ...]`: each picked edge at its own distance in one blend. On a
    /// 40 x 30 x 10 box, a chamfer of d takes d²/2 along its edge. Two that meet in a corner share
    /// the integral of (d1 - h)(d2 - h) over h from 0 to the smaller one. The distances are saved (and
    /// nothing is written without them), reopen to the same body, and are refused with another option,
    /// the wrong count or chained edges.
    #[test]
    fn each_picked_edge_takes_its_own_distance_in_one_chamfer() {
        let plate = || {
            let mut s = Session::default();
            run(&mut s, "solid.box", &json!({"length": 40, "width": 30, "height": 10, "body_name": "B"}));
            s
        };
        let volume = |s: &Session| {
            let body = s.world_state().unwrap().body("B").unwrap().body.clone();
            assert!(body.validity().is_empty(), "{:?}", body.validity());
            solidcraft_kernel::measure(&body).unwrap().volume
        };
        let near = |v: f64, want: f64| (v - want).abs() < 1e-9 * want;
        let shared = |a: f64, b: f64| {
            let h = a.min(b);
            a * b * h - (a + b) * h * h / 2.0 + h * h * h / 3.0
        };
        // Two parallel edges.
        let mut both = plate();
        let reply = run(
            &mut both,
            "solid.chamfer",
            &json!({"edges": [[20, 0, 10], [20, 30, 10]], "distance": 1, "edge_distances": [1, "3 mm"], "tangent_chain": false}),
        );
        assert_eq!(reply["warning"], json!(null), "{reply}");
        assert!(near(volume(&both), 12000.0 - 40.0 * (0.5 + 4.5)), "{}", volume(&both));
        let json = both.doc.to_json();
        assert!(json.contains("\"edge_distances\""), "{json}");
        let reopened = Session::new(solidcraft_doc::Document::from_json(&json).unwrap());
        assert_eq!(volume(&reopened).to_bits(), volume(&both).to_bits(), "reopened to another body");
        // Two edges meeting at the corner (40, 0, 10), in both orders and near equal; then all four.
        for (a, b) in [(1.0, 3.0), (3.0, 1.0), (2.0, 2.001), (0.01, 3.0), (2.0, 2.0)] {
            let mut s = plate();
            let p = json!({"edges": [[20, 0, 10], [40, 15, 10]], "distance": a, "edge_distances": [a, b], "tangent_chain": false});
            let reply = run(&mut s, "solid.chamfer", &p);
            assert_eq!(reply["warning"], json!(null), "{reply}");
            let want = 12000.0 - 20.0 * a * a - 15.0 * b * b + shared(a, b);
            assert!(near(volume(&s), want), "{a} and {b}: {} against {want}", volume(&s));
        }
        let mut s = plate();
        let edges = json!([[20, 0, 10], [40, 15, 10], [20, 30, 10], [0, 15, 10]]);
        run(&mut s, "solid.chamfer", &json!({"edges": edges, "distance": 1, "edge_distances": [1, 3, 2, 4], "tangent_chain": false}));
        let want = 12000.0 - 20.0 * (1.0 + 4.0) - 15.0 * (9.0 + 16.0) + shared(1.0, 3.0) + shared(3.0, 2.0) + shared(2.0, 4.0) + shared(4.0, 1.0);
        assert!(near(volume(&s), want), "all round the top: {} against {want}", volume(&s));
        // The upright edge at the corner too. All three chamfers share 3/4 there: the volume under
        // x + z < 2, y + z < 2 and x + y < 1 is 1/2 for z up to 1 and 1/3 - 1/12 above it.
        let mut s = plate();
        let edges = json!([[20, 0, 10], [40, 15, 10], [40, 0, 5]]);
        run(&mut s, "solid.chamfer", &json!({"edges": edges, "distance": 1, "edge_distances": [2, 2, 1], "tangent_chain": false}));
        let want = 12000.0 - 20.0 * 4.0 - 15.0 * 4.0 - 5.0 + shared(2.0, 2.0) + 2.0 * shared(2.0, 1.0) - 0.75;
        assert!(near(volume(&s), want), "three at a corner: {} against {want}", volume(&s));
        // One distance as large as the other two together leaves them no crease: refused with what fits.
        let p = json!({"edges": edges, "distance": 1, "edge_distances": [1, 3, 2], "tangent_chain": false});
        let e = plate().execute("solid.chamfer", &p).unwrap_err().to_string();
        assert!(e.contains("the largest distance that fits"), "{e}");
        // Faces beside them: the face's edges take `distance`.
        let mut s = plate();
        let p =
            json!({"faces": [[20, 15, 0]], "edges": [[20, 0, 10], [40, 15, 10]], "distance": 1, "edge_distances": [2, 3], "tangent_chain": false});
        run(&mut s, "solid.chamfer", &p);
        let want = 12000.0 - 20.0 * 4.0 - 15.0 * 9.0 + shared(2.0, 3.0) - 2.0 * (20.0 + 15.0) + 4.0 * shared(1.0, 1.0);
        assert!(near(volume(&s), want), "with a face: {} against {want}", volume(&s));
        // One edge picked at two points: with two distances it is refused, with one it is one chamfer.
        let twice = |list: Value| {
            let mut s = plate();
            let p = json!({"edges": [[10, 0, 10], [12, 0, 10]], "distance": 1, "edge_distances": list, "tangent_chain": false});
            s.execute("solid.chamfer", &p).map(|_| volume(&s)).map_err(|e| e.to_string())
        };
        let e = twice(json!([1, 2])).unwrap_err();
        assert!(e.contains("one edge is picked twice, with the distances 1 and 2 mm"), "{e}");
        assert!(near(twice(json!([2, 2])).unwrap(), 12000.0 - 20.0 * 4.0));
        // A chamfer in an inside corner that runs past its wall, beside one of another distance.
        let step = |list: Value| {
            let mut s = Session::default();
            run(&mut s, "solid.box", &json!({"length": 40, "width": 30, "height": 10, "body_name": "B"}));
            run(&mut s, "solid.box", &json!({"corner": [0, 0, 10], "length": 10, "width": 30, "height": 4, "operation": "join"}));
            let r = s.execute(
                "solid.chamfer",
                &json!({"edges": [[10, 15, 10], [40, 15, 0]], "distance": 1, "edge_distances": list, "tangent_chain": false}),
            );
            r.map(|_| volume(&s)).map_err(|e| e.to_string())
        };
        assert!(near(step(json!([3, 2])).unwrap(), 13200.0 + 30.0 * 4.5 - 30.0 * 2.0));
        assert_eq!(step(json!([5, 5])).is_ok(), step(json!([5, 4])).is_ok(), "{:?} and {:?}", step(json!([5, 5])), step(json!([5, 4])));
        // A chamfer of one distance writes no list.
        let mut one = plate();
        run(&mut one, "solid.chamfer", &json!({"edges": [[20, 0, 10]], "distance": 1}));
        assert!(!one.doc.to_json().contains("edge_distances"));
        // Refusals: another option, chained edges, the wrong count, a non-length.
        let picks = json!([[20, 0, 10], [20, 30, 10]]);
        let mut s = plate();
        let own = |list: Value| json!({"edges": picks, "distance": 1, "edge_distances": list, "tangent_chain": false});
        for (key, value) in [
            ("distance2", json!(2)),
            ("angle", json!("30 deg")),
            ("corner", json!("chamfer")),
            ("overflow", json!("keep_edges")),
            ("tangent_chain", json!(true)),
        ] {
            let mut p = own(json!([1, 3]));
            p[key] = value;
            let e = s.execute("solid.chamfer", &p).unwrap_err().to_string();
            assert!(e.contains(solidcraft_doc::EDGE_DISTANCES_TAKE), "{key}: {e}");
        }
        let mut chained = own(json!([1, 3]));
        chained.as_object_mut().unwrap().remove("tangent_chain");
        assert!(s.execute("solid.chamfer", &chained).unwrap_err().to_string().contains(solidcraft_doc::EDGE_DISTANCES_TAKE));
        let e = s.execute("solid.chamfer", &own(json!([1]))).unwrap_err().to_string();
        assert!(e.contains("gives 1 distances for 2 picked edges"), "{e}");
        assert!(s.execute("solid.chamfer", &own(json!([1, "30 deg"]))).is_err());
        assert!(s.execute("solid.chamfer", &own(json!([1, 0]))).is_err());
    }

    /// A chamfer with a distance per edge in a pattern, a mirror and converted to a fillet and back:
    /// each copy's edges take their own distances.
    #[test]
    fn a_chamfer_with_a_distance_per_edge_is_copied_and_converted_with_them() {
        let volume =
            |s: &Session| -> f64 { s.world_state().unwrap().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum() };
        let near = |v: f64, want: f64| (v - want).abs() < 1e-9 * want;
        let chamfer = json!({"edges": [[5, 0, 10], [5, 10, 10]], "distance": 1, "edge_distances": [1, 2], "tangent_chain": false, "name": "Bevels"});
        // Two bosses of 10 x 10 x 5 on a plate, both made by one pattern together with the chamfer.
        let mut s = Session::default();
        run(&mut s, "solid.box", &json!({"length": 40, "width": 10, "height": 5, "body_name": "B"}));
        run(&mut s, "solid.box", &json!({"corner": [0, 0, 5], "length": 10, "width": 10, "height": 5, "operation": "join", "name": "Boss"}));
        run(&mut s, "solid.chamfer", &chamfer);
        let boss = 500.0 - 10.0 * (0.5 + 2.0);
        assert!(near(volume(&s), 2000.0 + boss), "{}", volume(&s));
        run(&mut s, "solid.pattern.rectangular", &json!({"features": ["Boss", "Bevels"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 25}));
        assert!(near(volume(&s), 2000.0 + 2.0 * boss), "{}", volume(&s));
        // Changed, the copy follows.
        run(&mut s, "timeline.edit", &json!({"feature": "Bevels", "set": {"edge_distances": [2, 3]}}));
        let changed = 500.0 - 10.0 * (2.0 + 4.5);
        assert!(near(volume(&s), 2000.0 + 2.0 * changed), "{}", volume(&s));
        // To a fillet and back.
        let own = |s: &Session| match &s.doc.find_feature("Bevels").unwrap().kind {
            solidcraft_doc::FeatureKind::Chamfer { edge_distances: own, .. } | solidcraft_doc::FeatureKind::Fillet { edge_radii: own, .. } => {
                own.clone()
            }
            _ => panic!("a blend"),
        };
        let was = own(&s);
        run(&mut s, "solid.convert_blend", &json!({"feature": "Bevels", "target": "fillet"}));
        assert_eq!(own(&s), was);
        let round = 500.0 - 10.0 * (1.0 - std::f64::consts::FRAC_PI_4) * (4.0 + 9.0);
        assert!((volume(&s) - (2000.0 + 2.0 * round)).abs() < 1e-6 * round, "{}", volume(&s));
        run(&mut s, "solid.convert_blend", &json!({"feature": "Bevels", "target": "chamfer"}));
        assert_eq!(own(&s), was);
        assert!(near(volume(&s), 2000.0 + 2.0 * changed), "{}", volume(&s));
    }

    /// `solid.fillet edge_radii: [r, ...]`: each picked edge at its own radius in one blend. On a
    /// 40 x 30 x 10 box, the two long top edges at 1 and 3 each take the spandrel (1 - π/4) r²
    /// along their 40, exactly as two single fillets do; two top edges meeting at a corner at 1
    /// and 3 make one valid solid, removing more than the larger round alone and less than both
    /// rounds' full lengths. The radii are saved (and nothing is written without them), reopen to
    /// the same body, and are refused with another option, the wrong count or chained edges.
    #[test]
    fn each_picked_edge_takes_its_own_radius_in_one_fillet() {
        let plate = || {
            let mut s = Session::default();
            run(&mut s, "solid.box", &json!({"length": 40, "width": 30, "height": 10, "body_name": "B"}));
            s
        };
        let measured = |s: &Session| {
            let body = s.world_state().unwrap().body("B").unwrap().body.clone();
            assert!(body.validity().is_empty(), "{:?}", body.validity());
            solidcraft_kernel::measure(&body).unwrap()
        };
        let near = |v: f64, want: f64| (v - want).abs() < 1e-6 * want;
        // Two parallel edges, two radii, one call.
        let mut both = plate();
        let reply = run(
            &mut both,
            "solid.fillet",
            &json!({"edges": [[20, 0, 10], [20, 30, 10]], "radius": 1, "edge_radii": [1, "3 mm"], "tangent_chain": false}),
        );
        assert_eq!(reply["warning"], json!(null), "{reply}");
        let one_call = measured(&both).volume;
        // each round of radius r on a 90 deg edge of length L removes (1 - pi/4) r^2 L:
        // 12000 - 40 (1 - pi/4) (1 + 9)
        assert!(near(one_call, 11914.15926535898), "{one_call}");
        // The same as two single fillets.
        let mut twice = plate();
        run(&mut twice, "solid.fillet", &json!({"edges": [[20, 0, 10]], "radius": 1}));
        run(&mut twice, "solid.fillet", &json!({"edges": [[20, 30, 10]], "radius": 3}));
        assert!(near(one_call, measured(&twice).volume), "{one_call} vs {}", measured(&twice).volume);
        // Saved with the feature, and reopened to the same body.
        let json = both.doc.to_json();
        assert!(json.contains("\"edge_radii\""), "{json}");
        let reopened = Session::new(solidcraft_doc::Document::from_json(&json).unwrap());
        assert_eq!(measured(&reopened).volume.to_bits(), one_call.to_bits(), "reopened to another body");
        assert!(!twice.doc.to_json().contains("edge_radii"), "written without per-edge radii");
        // Two edges meeting at the corner (40, 0, 10), at 1 and 3.
        let mut corner = plate();
        let reply = run(
            &mut corner,
            "solid.fillet",
            &json!({"edges": [[20, 0, 10], [40, 15, 10]], "radius": 1, "edge_radii": [1, 3], "tangent_chain": false}),
        );
        assert_eq!(reply["warning"], json!(null), "{reply}");
        let v = measured(&corner).volume;
        eprintln!("corner at 1 and 3: volume {v:.6}");
        // between the r 3 round alone, 12000 - 30 (1 - pi/4) 9, and both rounds whole,
        // 12000 - 40 (1 - pi/4) - 30 (1 - pi/4) 9
        assert!(v < 11942.05750411731 && v > 11933.473430653208, "{v}");
        // Refusals: another style or option, the wrong count, chained edges, a non-length.
        let picks = json!([[20, 0, 10], [20, 30, 10]]);
        let mut s = plate();
        for extra in [
            json!({"type": "chord"}),
            json!({"fit": "reduce"}),
            json!({"corner": "g2"}),
            json!({"turn": "swept"}),
            json!({"setbacks": [{"vertex": [0, 0, 10], "distance": 2}]}),
            json!({"tangent_chain": true}),
            json!({}),
        ] {
            let mut p = json!({"edges": picks, "radius": 1, "edge_radii": [1, 3], "tangent_chain": false});
            for (k, v) in extra.as_object().unwrap() {
                p[k] = v.clone();
            }
            if extra.as_object().unwrap().is_empty() {
                p.as_object_mut().unwrap().remove("tangent_chain");
            }
            let e = s.execute("solid.fillet", &p).unwrap_err().to_string();
            assert!(e.contains(solidcraft_doc::EDGE_RADII_TAKE), "{extra}: {e}");
        }
        let e = s.execute("solid.fillet", &json!({"edges": picks, "radius": 1, "edge_radii": [1], "tangent_chain": false})).unwrap_err().to_string();
        assert!(e.contains("gives 1 radii for 2 picked edges"), "{e}");
        let e = s.execute("solid.fillet", &json!({"edges": picks, "radius": 1, "edge_radii": 1, "tangent_chain": false})).unwrap_err().to_string();
        assert!(e.contains("one per picked edge"), "{e}");
        assert!(s.execute("solid.fillet", &json!({"edges": picks, "radius": 1, "edge_radii": [1, "30 deg"], "tangent_chain": false})).is_err());
    }

    #[test]
    fn small_fillet_arc_midpoint_on_a_large_stepped_block_is_accepted_for_fillet_and_chamfer() {
        use solidcraft_geom::prelude::*;
        use solidcraft_kernel::api::record::Vec3;

        let mut s = Session::default();
        run(&mut s, "solid.box", &json!({"corner": [15, 0, -40], "length": 400, "width": 60, "height": 40, "body_name": "B"}));
        run(&mut s, "solid.box", &json!({"corner": [0, 20, -20], "length": 30, "width": 40, "height": 20, "operation": "join"}));
        run(&mut s, "solid.chamfer", &json!({"body": "B", "edges": [[7.5, 20, 0]], "distance": 5, "tangent_chain": false}));
        run(&mut s, "solid.fillet", &json!({"body": "B", "edges": [[7.5, 25, 0]], "radius": 2, "tangent_chain": false}));

        let y_mid = 25.0 + 2.0 * (std::f64::consts::FRAC_PI_8.det_tan() - std::f64::consts::FRAC_PI_8.det_sin());
        let z_mid = 2.0 * (std::f64::consts::FRAC_PI_8.det_cos() - 1.0);
        let want_mid = Vec3::new(15.0, y_mid, z_mid);

        let st = s.world_state().unwrap();
        let mb = st.body("B").unwrap();
        let before = solidcraft_kernel::measure(&mb.body).unwrap().volume;
        let mesh = mb.mesh();
        let arc_mid =
            mesh.edges.iter().map(|pts| crate::pick_pieces::polyline_mid(pts)).min_by(|a, b| a.dist(want_mid).total_cmp(&b.dist(want_mid))).unwrap();
        assert!(arc_mid.dist(want_mid) < 1e-6, "arc_mid {arc_mid:?} vs {want_mid:?}");

        let edges = json!([[15.0, 12.0, 0.0], [arc_mid.x, arc_mid.y, arc_mid.z], [15.0, 22.0, -2.5]]);
        for (cmd, size_key, pick, chain) in
            [("solid.fillet", "radius", edges.clone(), true), ("solid.chamfer", "distance", json!([[arc_mid.x, arc_mid.y, arc_mid.z]]), false)]
        {
            let mut copy = s.scratch();
            let reply = run(&mut copy, cmd, &json!({"body": "B", "edges": pick, size_key: 0.3, "tangent_chain": chain}));
            if chain {
                assert_eq!(reply["warning"], json!(null), "{cmd}: {reply}");
            }
            let body = copy.world_state().unwrap().body("B").unwrap().body.clone();
            assert!(body.validity().is_empty(), "{cmd}: {:?}", body.validity());
            let after = solidcraft_kernel::measure(&body).unwrap().volume;
            assert!((after - before).abs() > 0.01, "{cmd}: {after} vs {before}");
        }
    }

    #[test]
    fn shallow_tangent_arc_midpoint_on_a_large_body_is_not_confused_with_its_tangent_edge() {
        let end_x = 380.0 + 10.0 * 12f64.to_radians().det_sin();
        let end_y = 10.0 - 10.0 * 12f64.to_radians().det_cos();
        let mid_x = 380.0 + 10.0 * 6f64.to_radians().det_sin();
        let mid_y = 10.0 - 10.0 * 6f64.to_radians().det_cos();

        let mut s = Session::default();
        run(&mut s, "sketch.create", &json!({"plane": "XY"}));
        run(&mut s, "sketch.line", &json!({"points": [[0.0, 0.0], [380.0, 0.0]], "closed": false}));
        run(&mut s, "sketch.arc.center_point", &json!({"center": [380.0, 10.0], "start": [380.0, 0.0], "end": [end_x, end_y]}));
        run(&mut s, "sketch.line", &json!({"points": [[end_x, end_y], [end_x, 40.0], [0.0, 40.0], [0.0, 0.0]], "closed": false}));
        run(&mut s, "sketch.finish", &json!({}));
        run(&mut s, "solid.extrude", &json!({"distance": 10.0, "body_name": "B"}));

        let before = solidcraft_kernel::measure(&s.world_state().unwrap().body("B").unwrap().body).unwrap().volume;
        for (cmd, size_key) in [("solid.fillet", "radius"), ("solid.chamfer", "distance")] {
            let mut copy = s.scratch();
            let reply = run(&mut copy, cmd, &json!({"body": "B", "edges": [[mid_x, mid_y, 10.0]], size_key: 0.5, "tangent_chain": true}));
            assert_eq!(reply["warning"], json!(null), "{cmd}: {reply}");
            let body = copy.world_state().unwrap().body("B").unwrap().body.clone();
            assert!(body.validity().is_empty(), "{cmd}: {:?}", body.validity());
            let after = solidcraft_kernel::measure(&body).unwrap().volume;
            assert!((after - before).abs() > 0.01, "{cmd}: {after} vs {before}");
        }
    }
}
#[cfg(test)]
#[path = "fillet_connected_rounds_tests.rs"]
mod fillet_connected_rounds_tests;
