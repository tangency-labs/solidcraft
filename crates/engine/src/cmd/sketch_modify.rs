//! Sketch modify tools: trim, extend, break, fillet, chamfer, offset, mirror, circular and
//! rectangular patterns, move/copy and scale.

use cad_geom::det::DetMath;
use cad_geom::mirror_image::{ImageOrder, across, image_orders, opposite, same_place};
use solidcraft_geom::prelude::*;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cad_values::{Plane, Vec2};
use serde_json::{Value, json};
use solidcraft_doc::ProfileSel;
use solidcraft_kernel::planar;
use solidcraft_sketch::{
    ConstraintKind, ConvexOffsetFit, Curve, CurveKind, END_TOL, OffsetEnd, Shape, Sketch, SketchPatternKind, TwoCircles, Wire, WireSpace,
    intersections, intersections_within, touches_by_corner,
};

use super::optional_flag;
use super::sketch::{add_c, coincident_points, dof_now, edit, ids_of, line_or_axis_ref, mark_construction, measured_now, solve_current, unsolved};
use super::sketch_cut_notes as cut_notes;
use super::sketch_store;
use super::{CommandSpec, in_sketch};
use crate::params::{
    bad, bool_, expr, num, number_problem, out_of_range, req_expr, req_move2, req_vec2, scale_in_range, scale_problem, str_, string_list, vec2,
    vec2_list,
};
use crate::schema::sketch_modify::{
    BreakParams, BreakResult, ChamferDistanceAngleParams, ChamferEqualParams, ChamferResult, ChamferTwoParams, CircularPatternParams, ExtendParams,
    ExtendResult, FilletEditParams, FilletEditResult, FilletParams, FilletResult, MAX_BREAK_POINTS, MAX_COPIES, MAX_INSTANCES, MAX_OFFSET_CHAINS,
    MAX_OFFSET_CURVES, MAX_PATH_POINTS, MirrorParams, MirrorResult, MoveParams, MoveResult, OffsetBreakParams, OffsetBreakResult, OffsetEnds,
    OffsetParams, OffsetResult, OffsetSide, PatternResult, RectangularPatternParams, ScaleParams, ScaleResult, SketchFilletType, SpatialMoveParams,
    TransformParams, TransformResult, TrimOutcome, TrimParams, TrimPathParams, TrimPathResult, TrimResult, UsedUpLine,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

#[path = "sketch_fillet_edit.rs"]
mod fillet_edit;
#[path = "sketch_pattern.rs"]
mod pattern;
#[path = "sketch_spatial_move.rs"]
pub(super) mod spatial_move;
#[path = "sketch_support.rs"]
pub(super) mod support;

const TRIM_CONTRACT: TypedContract<TrimParams> = TypedContract::new();
const TRIM_PATH_CONTRACT: TypedContract<TrimPathParams> = TypedContract::new();
const BREAK_CONTRACT: TypedContract<BreakParams> = TypedContract::new();
const EXTEND_CONTRACT: TypedContract<ExtendParams> = TypedContract::new();
const FILLET_CONTRACT: TypedContract<FilletParams> = TypedContract::new();
const FILLET_EDIT_CONTRACT: TypedContract<FilletEditParams> = TypedContract::new();
const CHAMFER_EQUAL_CONTRACT: TypedContract<ChamferEqualParams> = TypedContract::new();
const CHAMFER_TWO_CONTRACT: TypedContract<ChamferTwoParams> = TypedContract::new();
const CHAMFER_DISTANCE_ANGLE_CONTRACT: TypedContract<ChamferDistanceAngleParams> = TypedContract::new();
const OFFSET_CONTRACT: TypedContract<OffsetParams> = TypedContract::new();
const OFFSET_BREAK_CONTRACT: TypedContract<OffsetBreakParams> = TypedContract::new();
const MIRROR_CONTRACT: TypedContract<MirrorParams> = TypedContract::new();
const MOVE_CONTRACT: TypedContract<MoveParams> = TypedContract::new();
const SCALE_CONTRACT: TypedContract<ScaleParams> = TypedContract::new();
const TRANSFORM_CONTRACT: TypedContract<TransformParams> = TypedContract::new();
const CIRCULAR_PATTERN_CONTRACT: TypedContract<CircularPatternParams> = TypedContract::new();
const RECTANGULAR_PATTERN_CONTRACT: TypedContract<RectangularPatternParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("sketch.fillet", "Fillet", crate::checked!("sketch.fillet", fillet))
        .in_sketch_part()
        .contract(&FILLET_CONTRACT)
        .output(output_schema_for::<FilletResult>)
        .at("SKETCH", "MODIFY")
        .icon("sketch_fillet")
        .enabled(in_sketch)
        .params(concat!("point: corner shared by two curves (\"l1.end\") | points: [corners] (all rounded alike: one radius, the rest equal; a corner is a point reference or {a, b}, the two curves meeting there) | a, b: two curves meeting at a corner: lines, arcs, conics and open control point splines (two lines that share no end are first brought to where they meet: the nearer end of a line that stops short moves there, and a line that runs past is cut there, losing its shorter piece; two whole circles that cross are cut there alike, each losing its shorter piece, and both crossings are rounded); at?: [x,y] on the circle chooses the side kept when rounding a circle with a line; tangent lines and circle with arc are refused; radius: expr (two parallel lines `a`, `b` that share no end are joined by a half circle instead, alone and not in `points`: its radius is half their spacing, so `radius` is only checked and otherwise ignored; `end`: \"start\" (default) or \"end\" picks which end of line `a`'s direction it closes, and both lines are cut back to its ends; lines that do not overlap are refused, and lines on one line are refused as parallel); type?: constant (default, an arc) or curvature (alias g2): a curvature-continuous round between two straight lines, for a corner that flows out of its lines: it touches the arc of `radius` in its middle, its curvature climbs from none at either line towards the middle, and it starts 1.91 times as far along the lines as the arc. It is an exact spline that the solver keeps in that shape, sized by the same radius dimension, and its corner stays held on both lines; lead_in?: with type curvature, how long the lead-in is over the usual one, 0.2 to 3 (default 1; a number or a unitless expression, kept as the number it is now): below 1 the round starts nearer the corner, for lines without room for more; it starts 1 + 0.91 x lead_in times as far along the lines as the arc (sketch.fillet.edit changes it later). Refused for a side that is an arc, circle, conic or spline, for 3D lines, for parallel lines, and for a radius that needs a line's whole length. An arc's radius that needs a line's whole length removes the line (`used_up_lines`: each with the `construction` line left in its place, if any, which now holds the points held on the line unless that would stop the sketch from solving or move it; `released`: the constraints that went with it, as {id, kind}; `warning`), and a smaller radius later does not bring it back. A corner that dimensions or constraints measure to stays as a virtual sharp corner on both curves' extensions (`virtual_corners`; the moved ones in `moved_to_virtual_corner`). A conic or control point spline side is cut back exactly to the tangent point and keeps its id (a conic's apex point moves with it; a spline keeps its degree and its knots past the cut, which becomes a knot). Refused: such a corner where it would have to stay as a virtual sharp corner (measured to, or a third curve ends there), a constraint on the cut curve other than a tangency at its far end, a held conic apex or a held spline control point that the cut moves, and a fit point spline (not supported yet). An ellipse's axis line is never a side of a corner (also for the chamfers). A corner of an offset's lines and arcs first releases that offset (also for the chamfers): its curves keep following their sources at the offset's distance, held by dimensions that keep its parameter, and an outer end whose point another curve shares stays straight across from its source's end, held by the line between the two or else by a new construction line (except at the corner being cut, and the ends of an offset made with `free_ends`) (`offset_released`: curve ids) In a 3D sketch, `a` and `b` (alone or as `points` entries) may be two drawn 3D lines that share an end point, for a tube bend: both are shortened and a 3D arc in their plane joins them, tangent to both, its radius a dimension with a parameter of its own; what held the sharp corner holds a 3D point kept there on both lines (`virtual_corners`). Refused there, with the reason: lines that share no end point or lie in one straight line, a radius that needs a whole line, 3D arcs, 3D splines and linked curves, and 3D corners mixed with planar ones", sketch_target_doc!(), created_doc!())),
    CommandSpec::new("sketch.fillet.edit", "Edit Fillet", crate::checked!("sketch.fillet.edit", fillet_edit::edit_fillet))
        .contract(&FILLET_EDIT_CONTRACT)
        .output(output_schema_for::<FilletEditResult>)
        .icon("sketch_fillet")
        .enabled(in_sketch)
        .params(concat!(
            "curves: [ids]: rounds of corners of two straight lines, each tangent to both; type?: constant (an arc) or curvature (alias g2), as in sketch.fillet; lead_in?: as in sketch.fillet, for rounds that are or become curvature-continuous. Give `type`, `lead_in` or both. \
             Each round keeps its id, its radius and its radius dimension (or its equal one), and the lines beside it get longer or shorter to its new ends; its mirror image changes with it. An arc that becomes a curvature-continuous round takes the usual lead-in (1) unless `lead_in` says otherwise; one that is so already keeps its own. \
             Refused, the sketch left as it was: a line without room for the new round (`lead_in` below 1 needs less), a fixed end, a constraint on an arc's centre or on what the other shape does not have, and a round that a pattern or an offset copies. Returns curves, released (constraints that went with the old shape's own points)",
            sketch_target_doc!(),
        )),
    CommandSpec::new("sketch.chamfer.equal_distance", "Equal Distance Chamfer", crate::checked!("sketch.chamfer.equal_distance", chamfer_equal))
        .in_sketch_part()
        .contract(&CHAMFER_EQUAL_CONTRACT)
        .output(output_schema_for::<ChamferResult>)
        .at("SKETCH", "MODIFY")
        .icon("sketch_chamfer")
        .enabled(in_sketch)
        .params(concat!("point | points: [corners] (every corner cut alike; a corner is a point reference or {a, b}) | a, b: a corner of two lines (two that share no end are first brought to where they meet, as in sketch.fillet); distance", sketch_target_doc!(), created_doc!())),
    CommandSpec::new("sketch.chamfer.distance_angle", "Distance and Angle Chamfer", crate::checked!("sketch.chamfer.distance_angle", chamfer_dist_angle))
        .in_sketch_part()
        .contract(&CHAMFER_DISTANCE_ANGLE_CONTRACT)
        .output(output_schema_for::<ChamferResult>)
        .at("SKETCH", "MODIFY")
        .icon("sketch_chamfer_angle")
        .enabled(in_sketch)
        .params(concat!("point | points: [corners] (every corner cut alike; a corner is a point reference or {a, b}, and a point's `a` is the first of its two lines in curve order) | a, b: a corner of two lines (two that share no end are first brought to where they meet, as in sketch.fillet); distance: along a, angle: deg from a", sketch_target_doc!(), created_doc!())),
    CommandSpec::new("sketch.chamfer.two_distance", "Two Distance Chamfer", crate::checked!("sketch.chamfer.two_distance", chamfer_two))
        .in_sketch_part()
        .contract(&CHAMFER_TWO_CONTRACT)
        .output(output_schema_for::<ChamferResult>)
        .at("SKETCH", "MODIFY")
        .icon("sketch_chamfer_two_distances")
        .enabled(in_sketch)
        .params(concat!("point | points: [corners] (every corner cut alike; a corner is a point reference or {a, b}, and a point's `a` is the first of its two lines in curve order) | a, b: a corner of two lines (two that share no end are first brought to where they meet, as in sketch.fillet); distance: along a, distance2: along b", sketch_target_doc!(), created_doc!())),
    CommandSpec::new("sketch.offset", "Offset", crate::checked!("sketch.offset", offset))
        .contract(&OFFSET_CONTRACT)
        .output(output_schema_for::<OffsetResult>)
        .at("SKETCH", "MODIFY")
        .icon("offset")
        .key("O")
        .enabled(in_sketch)
        .params(concat!(
            "curves: [ids], distance: number in mm or length expression (creates an editable dimension; positive = left of the chain, or toward `side`), side?: [x,y], chain?: bool (default true: the connected chain, including ends that only coincide). A corner is trimmed back to the crossing when the offset runs past it, and extended until the offset curves intersect when the corner falls short; ",
            "direction?: one_side|symmetric (default one_side) or symmetric?: bool (the same distance each way; no `side`, whose job it takes over), ",
            "distance2?: positive length expression (Two Sides: an independent distance the other way, as for `solid.extrude`). Each side is its own offset association, listed in `sides`; flip?: bool reverses the primary side; `param`/`param2` name the driving dimensions; ",
            "instances?: whole number or unitless expression, 1…100 (default 1): each instance after the first offsets the instance before it by the same distance again, so instance n stands n distances from the curves picked. Every instance of a side is driven by that side's own dimension, and each entry of `sides` names its `instance`; an instance the shape cannot take refuses the whole command; ",
            "free_ends?: bool (default false): let the ends of an open line or arc chain slide along the offset while keeping its distance; ends?: open|line|arc (default open): close both ends of each open chain with straight lines or half circles, listed in `ends` and last in `curves`. One side is joined to the curves picked, two sides to each other; with `instances`, the outermost offset is joined; construction?: bool (default false): the offset curves are construction geometry",
            sketch_target_doc!(),
            created_doc!()
        )),
    CommandSpec::new("sketch.offset.break", "Break Offset Association", crate::checked!("sketch.offset.break", break_offset))
        .contract(&OFFSET_BREAK_CONTRACT)
        .output(output_schema_for::<OffsetBreakResult>).icon("sketch_break")
        .enabled(in_sketch)
        .params(concat!("curve: derived offset curve id (retains geometry and makes its points editable)", sketch_target_doc!())),
    CommandSpec::new("sketch.trim", "Trim", crate::checked!("sketch.trim", trim))
        .in_sketch_part()
        .contract(&TRIM_CONTRACT)
        .output(output_schema_for::<TrimResult>)
        .at("SKETCH", "MODIFY")
        .icon("trim")
        .key("T")
        .enabled(in_sketch)
        .params(concat!("curve: id, at: [x,y] (the piece to remove: between the nearest crossings or points constrained onto the curve). Trimming a line, circle or arc that has offsets, or a piece of an offset's copy (from one curve, or from several lines and arcs), releases the offset first (offset_released: curve ids): each copy keeps following its source at the offset's distance, held by dimensions that keep the offset's parameter. Cutting a curve of a sketch pattern releases the pattern (released_patterns: ids): the copies stay as ordinary geometry", sketch_target_doc!(), created_doc!())),
    CommandSpec::new("sketch.trim.path", "Trim Along Path", crate::checked!("sketch.trim.path", trim_path))
        .in_sketch_part()
        .contract(&TRIM_PATH_CONTRACT)
        .output(output_schema_for::<TrimPathResult>)
        .icon("trim")
        .enabled(in_sketch)
        .params(concat!(
            "points: [[x,y]…] (2…2000 positions: a path drawn across the sketch). Every piece the path crosses is removed as `sketch.trim` removes the piece at that crossing, in the order the path crosses them; a piece crossed again after it is gone is not trimmed twice; offset copies are trimmed as `sketch.trim` trims them, keeping their distance; projected geometry, infinite lines, offset copies trim can't release and pieces trim refuses are passed over (why in `skipped`). dry_run?: bool (report without changing the design). One undo step → trimmed: [each trim's result], removed: [[[x,y]…]] (each removed piece as a polyline), released_patterns: ids of the sketch patterns it releases, as `sketch.trim` does",
            sketch_target_doc!(),
            created_doc!()
        )),
    CommandSpec::new("sketch.extend", "Extend", crate::checked!("sketch.extend", extend))
        .in_sketch_part()
        .contract(&EXTEND_CONTRACT)
        .output(output_schema_for::<ExtendResult>)
        .at("SKETCH", "MODIFY")
        .icon("extend")
        .enabled(in_sketch)
        .params(concat!("curve: id, at: [x,y] near the end to extend (a line runs on to the nearest curve, or the previewed reach when nothing is in the way; an arc grows along its circle and closes into a whole circle when nothing stops it) | curves: [id, id] (two lines or arcs of this sketch, grown until they meet and joined there), at?: [[x,y],[x,y]] (one point per curve: the end to grow; default the end nearest the meeting point). `curve` and `curves` exclude each other; the two-curve form returns moved: the meeting point's id; an offset's copy is released first, keeping its distance (its curves in `offset_released`)", sketch_target_doc!())),
    CommandSpec::new("sketch.break", "Break", crate::checked!("sketch.break", break_cmd))
        .in_sketch_part()
        .contract(&BREAK_CONTRACT)
        .output(output_schema_for::<BreakResult>)
        .at("SKETCH", "MODIFY")
        .icon("sketch_break")
        .enabled(in_sketch)
        .params(concat!(
            "curve: id, at: [x,y] (split at the nearest crossing or constrained point on each side, keeping all pieces. ",
            "At a shared end, the selected curve gets its own end there.) ",
            "| points: [[x,y]…] (1…1000 positions projected onto the curve, with duplicates merged; a position on a point already held on the curve, ",
            "such as a Divide Curve point, ends both pieces on that point; on a line or arc this includes a point held at another line's middle, ",
            "such as a center rectangle's centre). ",
            "A circle needs two distinct boundaries or projected points. ",
            "A drawn 3D line or arc splits at the point of it over each place given, into lines or arcs of its circle; ",
            "the new pieces are in created.wires. Breaking a circle of a sketch pattern releases the pattern (released_patterns: ids): the copies stay as ordinary geometry",
            sketch_target_doc!(),
            created_doc!()
        )),
    CommandSpec::new("sketch.scale", "Sketch Scale", crate::checked!("sketch.scale", scale))
        .in_sketch_part()
        .contract(&SCALE_CONTRACT)
        .output(output_schema_for::<ScaleResult>)
        .at("SKETCH", "MODIFY")
        .icon("sketch_scale")
        .enabled(in_sketch)
        .params(concat!("entities: [curve/point ids], base: [x,y] or point ref, factor: number; the driving length and radius dimensions wholly inside the selection scale too (a formula becomes `(formula) * factor`); a hold tying the selection to a point that stays is let go when the scale moves away from it", sketch_target_doc!())),
    CommandSpec::new("sketch.transform", "Transform", crate::checked!("sketch.transform", transform))
        .contract(&TRANSFORM_CONTRACT)
        .output(output_schema_for::<TransformResult>)
        .at("SKETCH", "MODIFY")
        .icon("sketch_move")
        .key("G")
        .enabled(in_sketch)
        .params(concat!("entities: [curve/point ids], factor?: number (scale), scale_x?, scale_y?: width and height factors apart, along the sketch's axes (default factor; a circle becomes an ellipse and an arc an exact rational spline; refused with texts, groups or driving dimensions in the selection), angle?: degrees (turn), center?: [x,y] or point ref (what scales and turns stay put; default [0,0]), translate?: [dx,dy] (applied last); scales, turns and moves in one step; a free point held only to the picked geometry (a rounded rectangle's centre) goes with it; returns `released`: the constraints tying the picked geometry to what stays that the change let go, as {id, kind}", sketch_target_doc!())),
    CommandSpec::new("sketch.move", "Move/Copy Sketch Entities", crate::checked!("sketch.move", move_copy))
        .in_sketch_part()
        .contract(&MOVE_CONTRACT)
        .output(output_schema_for::<MoveResult>)
        .at("SKETCH", "MODIFY")
        .icon("sketch_move")
        .key("M")
        .enabled(in_sketch)
        .params(concat!("entities: [ids], translate?: [dx,dy], angle?: deg, center?: [x,y], copy?: bool, z?: mm along the sketch's normal (3D sketches: the moved lines, arcs and fit-point splines become drawn 3D curves (arcs exact) that far off the plane, and drawn picks move that far along it); rotate_constraints?: bool (default true; false keeps constraints unchanged); a rotation turns the constraints tied to the sketch axes when all their geometry moves (horizontal and vertical relations and dimensions swap at odd quarter turns and stay at half turns, line angles turn with the line) and removes the horizontal and vertical ones that cannot hold at other angles; picking a text outline or linked point transforms its whole text source once, and copies remain editable text; copy also accepts drawn 3D curves, preserving exact arcs and height above the sketch plane; a turned rectangle keeps its shape: parallel and perpendicular relations replace the horizontal and vertical ones lost; `wire@index` (or `wire.start`, `wire.end`, `wire.through`, `wire.<n>`) picks a drawn 3D point, a drawn curve's id the whole curve: they move with the rest, along the plane and by `z` along its normal; returns `released`: the constraints tying the moved geometry to what stays that the move let go, as {id, kind}, and `added`: the relations put in their place, as {id, kind}", sketch_target_doc!(), " Optional `spatial`: {center?: [x,y,z] world mm, rotation?: [rx,ry,rz] world degrees (X then Y then Z), translate?: [dx,dy,dz] world mm}. It excludes top-level translate, angle, center and z. Entire planar curves can become exact 3D curves; Copy leaves the originals. The reply adds promoted (newly spatial IDs) and removed_constraints.", created_doc!())),
    CommandSpec::new("sketch.mirror", "Mirror", crate::checked!("sketch.mirror", mirror))
        .in_sketch_part()
        .contract(&MIRROR_CONTRACT)
        .output(output_schema_for::<MirrorResult>)
        .at("SKETCH", "PATTERN")
        .icon("sketch_mirror")
        .enabled(in_sketch)
        .params(concat!("entities: [curve/point ids], line: straight curve id, x / y for a sketch axis, or {axis: X|Y|Z} for an origin axis (the mirror line is the axis's projection into the sketch plane; an axis perpendicular to the plane is refused) (symmetry constraints are added); join?: bool (default false), for curves mirrored one after another across one line: a point already tied to its copy across it keeps that copy, so the copies meet as their sources do, and a curve whose mirror image is already in the sketch is tied to it, not copied again", sketch_target_doc!(), created_doc!())),
    CommandSpec::new("sketch.pattern.circular", "Circular Pattern", crate::checked!("sketch.pattern.circular", pattern_circular))
        .contract(&CIRCULAR_PATTERN_CONTRACT)
        .output(output_schema_for::<PatternResult>)
        .at("SKETCH", "PATTERN")
        .icon("sketch_circ_pattern")
        .enabled(in_sketch)
        .params(concat!("entities: [ids], center: [x,y] or point ref, count: a whole number 1…500 (1 keeps the original alone, no copy) or a unitless expression that works out to a whole number 2…500 (retained through edits), angle?: total deg, number or expression (default 360); alignment?: left|center|right (default right); reversed?: bool (default false). Quantity includes the original. Center balances copies around it; reversed flips the direction and extra side for even totals. Partial arcs span angle with angle/(count-1) spacing; full turns use angle/count. Adds associative pattern constraints; a coordinate center creates a constrainable point. Returns pattern and center ids. pattern?: existing pattern id to edit (omitted values retained; surviving instance ids retained); lost_with_copies?: [{constraint, type}], the constraints and dimensions that were on copies an edit no longer makes", sketch_target_doc!(), created_doc!())),
    CommandSpec::new("sketch.pattern.rectangular", "Rectangular Pattern", crate::checked!("sketch.pattern.rectangular", pattern_rect))
        .contract(&RECTANGULAR_PATTERN_CONTRACT)
        .output(output_schema_for::<PatternResult>)
        .at("SKETCH", "PATTERN")
        .icon("sketch_rect_pattern")
        .enabled(in_sketch)
        .params(concat!("entities: [ids], count, spacing; count2?, spacing2?; counts: positive integer numbers or expressions, at most 500 instances total; spacings: length numbers or expressions; direction?, direction2?: sketch line ids (live references); dir?, dir2?: [x,y] vectors (defaults: sketch x, perpendicular to direction 1); alignment?, alignment2?: left|center|right (default right). Signed spacings reverse each direction. reversed?, reversed2?: bool (default false); reverses placement and the extra side of even centered totals. distance1?, distance2?: count_spacing (default) | count_extent | spacing_extent | count_list, what sets each direction, as in solid.pattern.rectangular; extent1?, extent2?: original to last copy, a length number or expression above zero (count_extent spreads the count over it, spacing_extent fits as many spacings as it holds); spacing_list1?, spacing_list2?: [lengths] the gaps of count_list, used in turn; copy_at_end1?, copy_at_end2?: bool, with spacing_extent a last copy at the extent's end. A count or spacing the type works out is not read. Quantities include the original. Adds associative pattern constraints. Returns pattern id. pattern?: existing pattern id to edit (omitted values retained; surviving instance ids retained); lost_with_copies?: [{constraint, type}], the constraints and dimensions that were on copies an edit no longer makes", sketch_target_doc!(), created_doc!())),
];

/// A reply built from its typed value, which is what the command's output schema describes.
fn reply(cmd: &str, value: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(value).map_err(|e| bad(cmd, e.to_string()))
}

/// The strings of a JSON list, or `None` when it isn't one.
fn strings(v: &Value) -> Option<Vec<String>> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
}

const TOL: f64 = 1e-7;

fn curve_by_id(sk: &Sketch, id: &str, cmd: &str) -> Result<usize> {
    curve_by_id_with(sk, id, cmd, false)
}

/// [`curve_arg`] for Trim, Extend and Break, which also take a projected (linked) curve and cut
/// a live copy of it (#8979, [`detach_linked`]).
fn live_curve_arg(sk: &Sketch, p: &Value, cmd: &str) -> Result<usize> {
    let id = str_(p, "curve").ok_or_else(|| bad(cmd, "`curve` must be a curve id"))?;
    curve_by_id_with(sk, id, cmd, true)
}

/// Why a linked curve cannot be cut live: its link is lost, it is text or a free-form curve
/// (`split_at` cannot cut those yet), or it is the hidden source of pieces already cut from it.
fn refuse_unlive(sk: &Sketch, ci: usize, cmd: &str) -> Result<()> {
    let Some(curve) = sk.curves.get(ci) else { return Ok(()) };
    let id = &curve.id;
    if sk.is_text_curve(ci) {
        return Err(bad(cmd, format!("`{id}` is text from a link: use Break Link on it first")));
    }
    if curve.link.as_deref().and_then(|l| sk.link(l)).is_some_and(|l| l.lost) {
        return Err(bad(cmd, format!("`{id}` is projected from a link that is lost: use Repair Link or Break Link on it first")));
    }
    if curve.kind.is_freeform() || matches!(curve.kind, CurveKind::Conic { .. }) {
        return Err(bad(cmd, format!("`{id}` is a projected spline, ellipse or conic, which cannot be cut live yet: use Break Link on it first")));
    }
    if sk.cut_source_of(ci) {
        let pieces: Vec<&str> = sk.curves.iter().filter(|c| c.cut_from.as_deref() == Some(id.as_str())).map(|c| c.id.as_str()).collect();
        return Err(bad(cmd, format!("`{id}` is projected from the model and already cut into {}: edit those pieces", pieces.join(", "))));
    }
    Ok(())
}

fn curve_by_id_with(sk: &Sketch, id: &str, cmd: &str, live: bool) -> Result<usize> {
    let c = sk.curve_index(id).ok_or_else(|| bad(cmd, format!("unknown curve `{id}`")))?;
    if sk.is_control_polygon_segment(c) {
        return Err(bad(cmd, "control polygon sides cannot be trimmed, split, or extended"));
    }
    if sk.curves.get(c).is_some_and(|curve| curve.spline_handle_of.is_some()) {
        return Err(bad(cmd, "spline tangent construction lines cannot be trimmed, split, or extended"));
    }
    if sk.is_linked_curve(c) {
        if live {
            refuse_unlive(sk, c, cmd)?;
        } else {
            let action = match cmd {
                "sketch.trim" => "Trim",
                "sketch.extend" => "Extend",
                "sketch.break" => "Break",
                _ => "edit",
            };
            return Err(bad(cmd, format!("`{id}` is projected from the model — use Break Link on it, then {action} again")));
        }
    }
    if sk.is_freeform_offset_output(id)
        || sk.offsets.iter().filter_map(|offset| offset.topology.as_ref()).any(|topology| topology.roles.iter().any(|role| role.output == id))
    {
        return Err(bad(
            cmd,
            "break the offset association before editing its output: run Break Offset Association (sketch.offset.break) on it first",
        ));
    }
    super::sketch_group::refuse_members(sk, &[id.to_string()], cmd)?;
    Ok(c)
}

/// The curve ids a sketch holds, to tell afterwards which pieces a cut made.
fn curve_ids(sk: &Sketch) -> std::collections::BTreeSet<String> {
    sk.curves.iter().map(|c| c.id.clone()).collect()
}

/// The pieces a Break or Trim cut `curve` into, in order, for the features that list it to
/// follow ([`solidcraft_doc::Document::follow_split_curve`]): none when the cut made no new
/// curve. `before` holds the curve ids from before the cut. A linked curve's pieces are cut from
/// a source that stays whole, so lists naming that source keep it.
fn cut_pieces(sk: &Sketch, curve: &str, before: &std::collections::BTreeSet<String>) -> Option<Vec<String>> {
    let new: Vec<String> = sk.curves.iter().filter(|c| c.cut_from.is_none() && !before.contains(&c.id)).map(|c| c.id.clone()).collect();
    if new.is_empty() {
        return None;
    }
    let mut pieces: Vec<String> = sk.curve_index(curve).map(|_| curve.to_string()).into_iter().collect();
    pieces.extend(new);
    Some(pieces)
}

/// Leaves out the cuts of a curve the whole stroke left nothing of: a feature that lists it keeps
/// its name and says the curve is missing, as after Delete. Following the cuts would take it off
/// the list, and an empty list stands for every curve of the sketch (#42923).
fn drop_vanished(sk: &Sketch, cuts: &mut Vec<(String, Vec<String>)>) {
    // Each piece's curve from before the stroke, also when a piece was cut again.
    let mut drawn: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    for (curve, pieces) in cuts.iter() {
        let from = drawn.get(curve).unwrap_or(curve).clone();
        drawn.insert(curve.clone(), from.clone());
        for piece in pieces {
            drawn.insert(piece.clone(), from.clone());
        }
    }
    let left: std::collections::BTreeSet<&String> = drawn.iter().filter(|(id, _)| sk.curve_index(id).is_some()).map(|(_, from)| from).collect();
    cuts.retain(|(curve, _)| drawn.get(curve).is_some_and(|from| left.contains(from)));
}

/// Make a projected (linked) curve live-cuttable (#8979): it stays whole in its link, as hidden
/// construction, and a sketch-owned copy of it takes its place, tied to it by ordinary
/// constraints, so Trim, Extend and Break run on the copy as on any curve and the pieces follow
/// the link when it rebuilds. Returns the copy's index, or `ci` itself for a curve that is not
/// linked. A curve already cut once has pieces of its own, which are edited directly.
fn detach_linked(sk: &mut Sketch, ci: usize, cmd: &str) -> Result<usize> {
    if !sk.is_linked_curve(ci) {
        return Ok(ci);
    }
    refuse_unlive(sk, ci, cmd)?;
    let src = sk.curves.get(ci).cloned().ok_or_else(|| bad(cmd, "curve"))?;
    let here = |sk: &Sketch, p: usize| sk.point(p).ok_or_else(|| bad(cmd, "the projected curve's point is missing"));
    let (kind, prefix, joins, equal) = match src.kind {
        CurveKind::Line { a, b } => {
            let (pa, pb) = (here(sk, a)?, here(sk, b)?);
            let (na, nb) = (sk.add_point(pa, None)?, sk.add_point(pb, None)?);
            (CurveKind::Line { a: na, b: nb }, "l", vec![(na, a), (nb, b)], true)
        }
        CurveKind::Arc { c, a, b } => {
            let (pc, pa, pb) = (here(sk, c)?, here(sk, a)?, here(sk, b)?);
            let (nc, na, nb) = (sk.add_point(pc, None)?, sk.add_point(pa, None)?, sk.add_point(pb, None)?);
            (CurveKind::Arc { c: nc, a: na, b: nb }, "a", vec![(nc, c), (na, a), (nb, b)], false)
        }
        CurveKind::Circle { c, r } => {
            let nc = sk.add_point(here(sk, c)?, None)?;
            (CurveKind::Circle { c: nc, r }, "c", vec![(nc, c)], false)
        }
        _ => return Err(bad(cmd, "not supported yet for ellipses, splines and conics")),
    };
    let id = sk.fresh(prefix)?;
    sk.curves.push(Curve {
        id: id.clone(),
        kind,
        construction: src.construction,
        reversed: src.reversed,
        link: None,
        centerline: src.centerline,
        fixed: false,
        infinite: false,
        spline_handle_of: None,
        spline_control_polygon_of: None,
        cut_from: Some(src.id.clone()),
    });
    let copy = sk.curves.len() - 1;
    for (p, q) in joins {
        add_c(sk, ConstraintKind::Coincident { p, q })?;
    }
    // A line stays on the source's line and an arc or circle on its circle, whatever later cuts
    // take away of the ends tied above.
    if equal {
        add_c(sk, ConstraintKind::Collinear { a: copy, b: ci })?;
    } else {
        add_c(sk, ConstraintKind::Equal { a: copy, b: ci })?;
    }
    // The source no longer joins profiles or shows: its pieces stand for it.
    if let Some(c) = sk.curves.get_mut(ci) {
        c.construction = true;
    }
    Ok(copy)
}

/// Construction lines and centerlines guide the drawing and are never part of a profile.
fn guide_curve(sk: &Sketch, c: usize) -> bool {
    sk.curves.get(c).is_some_and(|c| c.construction || c.centerline)
}

/// The curve a fillet or chamfer adds between two guide curves is construction too: solid, it
/// would join the sketch's profiles. A corner with a solid side gets a solid curve.
pub(super) fn keep_guide_corner(sk: &mut Sketch, new: usize, sides: [usize; 2]) {
    if sides.iter().all(|side| guide_curve(sk, *side))
        && let Some(cu) = sk.curves.get_mut(new)
    {
        cu.construction = true;
    }
}

/// Parameter of `p` on the bounded shape, ends included.
fn on_bounded(sh: &Shape, p: Vec2) -> Option<f64> {
    if sh.dist(p) > TOL * 10.0 {
        return None;
    }
    let t = sh.param(p);
    let (t0, t1) = sh.range();
    let slack = match *sh {
        Shape::Line { a, b } => TOL * 10.0 / a.dist(b).max(1e-12),
        Shape::Round { r, .. } => TOL * 10.0 / r.max(1e-12),
    };
    if sh.is_full() || (t >= t0 - slack && t <= t1 + slack) { Some(t) } else { None }
}

/// Points where other curves meet curve `ci` (crossings and end points touching it), with the
/// curve that makes each one and the parameter on `ci`.
fn cut_points(sk: &Sketch, ci: usize, cmd: &str) -> Result<Vec<(f64, Vec2, usize)>> {
    let Some(sh) = sk.shape(ci) else { return Ok(Vec::new()) };
    let mut out: Vec<(f64, Vec2, usize)> = Vec::new();
    let sources = sk.cut_sources();
    for (oi, _) in sk.curves.iter().enumerate() {
        if oi == ci || sources.get(oi).copied().unwrap_or(false) {
            continue;
        }
        let Some(other) = sk.shape(oi) else { continue };
        // A line or circle the solver made tangent to a circle touches it within rounding noise,
        // and the exact roots miss it whenever the noise falls outside: the touch counts as a
        // cut, as profile detection counts it (#588), or trim deletes the whole curve (#5074).
        let mut pts = intersections_within(&sh, &other, TOL * 10.0);
        // Overlapping or touching ends that the analytic intersection misses (parallel lines).
        if let Shape::Line { a, b } = other {
            pts.extend([a, b]);
        }
        if let Shape::Round { sweep, .. } = other
            && sweep < TAU - 1e-12
        {
            pts.extend([other.point(0.0), other.point(sweep)]);
        }
        // An infinite line (#1359) cuts wherever its line crosses, beyond its two points too.
        let other_infinite = sk.curves.get(oi).is_some_and(|c| c.infinite);
        for q in pts {
            if (other_infinite || on_bounded(&other, q).is_some())
                && let Some(t) = on_bounded(&sh, q)
            {
                add_cut(sk, &mut out, (t, q, oi));
            }
        }
    }
    for (q, oi) in super::sketch_freeform::analytic_cut_points(sk, ci, cmd)? {
        if let Some(t) = on_bounded(&sh, q) {
            add_cut(sk, &mut out, (t, q, oi));
        }
    }
    Ok(out)
}

/// One cut per place. Where several curves cut at one place, the one with an end there is kept:
/// [`pin`] makes the new end coincident with it. Pinned onto a curve passing through instead,
/// the end came loose when a later trim removed that curve: two circles touching where a
/// rectangle's side crossed them came apart once the side was trimmed away (#8612).
fn add_cut(sk: &Sketch, out: &mut Vec<(f64, Vec2, usize)>, cut: (f64, Vec2, usize)) {
    let ends_at = |oi: usize, q: Vec2| {
        sk.curves
            .get(oi)
            .and_then(|c| c.kind.ends())
            .is_some_and(|(a, b)| [a, b].iter().any(|e| sk.point(*e).is_some_and(|p| p.dist(q) < TOL * 10.0)))
    };
    match out.iter_mut().find(|(_, x, _)| x.dist(cut.1) < TOL * 10.0) {
        Some(known) if !ends_at(known.2, known.1) && ends_at(cut.2, cut.1) => known.2 = cut.2,
        Some(_) => {}
        None => out.push(cut),
    }
}

/// Constrain a new end point onto the curve that cut there.
pub(super) fn pin(sk: &mut Sketch, p: usize, cutter: usize) -> Result<()> {
    let at = sk.point(p).unwrap_or_default();
    // An end point of the cutter there: coincident with it; otherwise on the curve.
    let ends: Vec<usize> = sk.curves.get(cutter).and_then(|c| c.kind.ends()).map(|(a, b)| vec![a, b]).unwrap_or_default();
    if let Some(e) = ends.into_iter().find(|e| sk.point(*e).is_some_and(|q| q.dist(at) < TOL * 10.0)) {
        if e != p {
            add_c(sk, ConstraintKind::Coincident { p, q: e })?;
            drop_implied_point_on_curve(sk, p, e);
        }
        return Ok(());
    }
    add_c(sk, ConstraintKind::PointOnCurve { p, c: cutter })?;
    Ok(())
}

/// Points `p` and `q` were just made coincident: a Point On Curve holding either one on a curve
/// the other ends is implied by that and goes. Two crossing lines trimmed back to a corner kept
/// the first trim's end-on-line beside the second trim's end-to-end, a constraint that held
/// nothing (#15619).
fn drop_implied_point_on_curve(sk: &mut Sketch, p: usize, q: usize) {
    let ends_at = |c: usize, x: usize| sk.curves.get(c).and_then(|c| c.kind.ends()).is_some_and(|(a, b)| a == x || b == x);
    let implied: Vec<bool> = sk
        .constraints
        .iter()
        .map(|k| match k.kind {
            ConstraintKind::PointOnCurve { p: x, c } => (x == p && ends_at(c, q)) || (x == q && ends_at(c, p)),
            _ => false,
        })
        .collect();
    let mut drop = implied.into_iter();
    sk.constraints.retain(|_| !drop.next().unwrap_or(false));
}

/// Split curve `ci` at interior parameters `ts` (sorted). Returns the pieces in parameter
/// order (the first keeps the original index) and the new points.
///
/// `cmd` is the command the caller used (`sketch.trim`, `sketch.trim.path`, `sketch.break`):
/// a refusal names the command the caller can write, never an internal step.
fn split_at(sk: &mut Sketch, ci: usize, ts: &[f64], cmd: &str) -> Result<(Vec<usize>, Vec<usize>)> {
    let sh = sk.shape(ci).ok_or_else(|| bad(cmd, "curve"))?;
    let kind = sk.curves.get(ci).map(|c| c.kind.clone()).ok_or_else(|| bad(cmd, "curve"))?;
    let construction = sk.curves.get(ci).is_some_and(|c| c.construction);
    let cut_from = sk.curves.get(ci).and_then(|c| c.cut_from.clone());
    let mut pts = Vec::new();
    for t in ts {
        pts.push(sk.add_point(sh.point(*t), None)?);
    }
    let mut pieces = vec![ci];
    let mut push = |sk: &mut Sketch, kind: CurveKind, prefix: &str| -> Result<()> {
        let id = sk.fresh(prefix)?;
        sk.curves.push(Curve {
            id,
            kind,
            construction,
            reversed: false,
            link: None,
            centerline: false,
            fixed: false,
            infinite: false,
            spline_handle_of: None,
            spline_control_polygon_of: None,
            cut_from: cut_from.clone(),
        });
        pieces.push(sk.curves.len() - 1);
        Ok(())
    };
    match kind {
        CurveKind::Line { a, b } => {
            let mut chain = vec![a];
            chain.extend(&pts);
            chain.push(b);
            if let Some(c) = sk.curves.get_mut(ci) {
                c.kind = CurveKind::Line { a, b: chain.get(1).copied().unwrap_or(b) };
            }
            for w in chain.windows(2).skip(1) {
                push(sk, CurveKind::Line { a: w[0], b: w[1] }, "l")?;
            }
        }
        CurveKind::Arc { c, a, b } => {
            let mut chain = vec![a];
            chain.extend(&pts);
            chain.push(b);
            if let Some(cu) = sk.curves.get_mut(ci) {
                cu.kind = CurveKind::Arc { c, a, b: chain.get(1).copied().unwrap_or(b) };
            }
            for w in chain.windows(2).skip(1) {
                push(sk, CurveKind::Arc { c, a: w[0], b: w[1] }, "a")?;
            }
        }
        CurveKind::Circle { c, .. } => {
            if pts.len() < 2 {
                return Err(bad(cmd, "a circle needs two points to split at"));
            }
            // An arc has no radius of its own for a pattern relation to follow (#27474).
            sk.release_pattern_radius(ci);
            let mut chain = pts.clone();
            if let Some(f) = pts.first() {
                chain.push(*f);
            }
            if let Some(cu) = sk.curves.get_mut(ci) {
                cu.kind = CurveKind::Arc { c, a: chain[0], b: chain[1] };
                cu.reversed = false;
            }
            for w in chain.windows(2).skip(1) {
                push(sk, CurveKind::Arc { c, a: w[0], b: w[1] }, "a")?;
            }
        }
        _ => return Err(bad(cmd, "not supported yet for ellipses, splines and conics")),
    }
    // Every piece cut from a projected curve (#8979) is tied to its source here, whichever
    // command split it (Trim, Break, Fillet, Corner), so none is left behind when the model moves.
    for &p in &pieces {
        tie_to_source(sk, p)?;
    }
    Ok((pieces, pts))
}

/// Points placed at a share of curve `ci`'s length (Divide Curve) stay on what is left of it, free to
/// slide: a trim or a break changes the length they share, and holding the shares would move them.
pub(super) fn loosen_along(sk: &mut Sketch, ci: usize) {
    for k in &mut sk.constraints {
        if let ConstraintKind::PointAlong { p, c, .. } = k.kind
            && c == ci
        {
            k.kind = ConstraintKind::PointOnCurve { p, c };
        }
    }
}

/// Keep the pieces of a split tied together: lines collinear, arcs on one circle. Pieces cut
/// from one projected curve (#8979) are each tied to that source instead, which holds them to
/// each other as well, so deleting any one of them leaves the others following the model.
fn tie(sk: &mut Sketch, pieces: &[usize]) -> Result<()> {
    for &p in pieces {
        tie_to_source(sk, p)?;
    }
    for w in pieces.windows(2) {
        let (a, b) = (w[0], w[1]);
        // Only a source still in the sketch ties them; pieces naming one that is gone keep the
        // tie to each other.
        let source = |i: usize| sk.curves.get(i).and_then(|c| c.cut_from.as_deref()).and_then(|id| sk.curve_index(id));
        if source(a).is_some() && source(a) == source(b) {
            continue;
        }
        let line = matches!(sk.curves.get(a).map(|c| &c.kind), Some(CurveKind::Line { .. }));
        add_c(sk, if line { ConstraintKind::Collinear { a, b } } else { ConstraintKind::Equal { a, b } })?;
    }
    Ok(())
}

/// Tie piece `ci` to the hidden source it was cut from (#8979), if it names one and is not tied
/// yet: a line collinear with it, an arc or circle of its radius. One tie per piece, so no piece
/// depends on a sibling that may be deleted.
fn tie_to_source(sk: &mut Sketch, ci: usize) -> Result<()> {
    let Some(src) = sk.curves.get(ci).and_then(|c| c.cut_from.as_deref()).and_then(|id| sk.curve_index(id)) else { return Ok(()) };
    if src == ci {
        return Ok(());
    }
    // Only the tie of the piece's kind counts: Equal between lines is an equal length, which
    // does not hold the piece on the source's line.
    let line = matches!(sk.curves.get(ci).map(|c| &c.kind), Some(CurveKind::Line { .. }));
    let tied = sk.constraints.iter().any(|k| match k.kind {
        ConstraintKind::Collinear { a, b } if line => (a == ci && b == src) || (a == src && b == ci),
        ConstraintKind::Equal { a, b } if !line => (a == ci && b == src) || (a == src && b == ci),
        _ => false,
    });
    if tied {
        return Ok(());
    }
    add_c(sk, if line { ConstraintKind::Collinear { a: ci, b: src } } else { ConstraintKind::Equal { a: ci, b: src } })?;
    Ok(())
}

/// Dimensions and relations that measure the whole of curve `ci` (a line's length, an equal
/// length, its midpoint, an arc's length or sweep) would stay on the piece that keeps its id
/// after a trim and stretch that piece back to the old size, moving the rest of the sketch. A
/// length becomes the distance between the curve's old ends, as a fillet keeps it to its virtual
/// corner (it goes with an end the trim removes); the others go.
fn release_extent(sk: &mut Sketch, ci: usize) {
    let ends = match sk.curves.get(ci).map(|c| &c.kind) {
        Some(CurveKind::Line { a, b }) => Some((*a, *b)),
        _ => None,
    };
    sk.constraints.retain_mut(|k| match k.kind {
        ConstraintKind::Length { l, value } if l == ci => match ends {
            Some((p, q)) => {
                k.kind = ConstraintKind::Distance { p, q, value };
                true
            }
            None => false,
        },
        ConstraintKind::Equal { a, b } if ends.is_some() && (a == ci || b == ci) => false,
        ConstraintKind::EqualLineArc { a, b } if a == ci || b == ci => false,
        ConstraintKind::Midpoint { p, l } if l == ci => {
            k.kind = ConstraintKind::PointOnCurve { p, c: ci };
            true
        }
        ConstraintKind::ArcLength { c, .. } | ConstraintKind::ArcSweep { c, .. } if c == ci => false,
        _ => true,
    });
}

/// Keep each attached point on the piece that contains it. A piece that now uses the
/// point as its endpoint already supplies the attachment through that shared endpoint.
fn rebind_attached_points(sk: &mut Sketch, ci: usize, keep: &[usize]) {
    let pieces: Vec<_> = keep.iter().filter_map(|&i| Some((i, sk.shape(i)?, sk.curves.get(i)?.kind.ends()?))).collect();
    let points = &sk.points;
    sk.constraints.retain_mut(|k| {
        let ConstraintKind::PointOnCurve { p, c } = &mut k.kind else { return true };
        if *c != ci || k.driven {
            return true;
        }
        if pieces.iter().any(|(_, _, (a, b))| *p == *a || *p == *b) {
            return false;
        }
        if let Some(point) = points.get(*p)
            && let Some((owner, ..)) = pieces.iter().find(|(_, shape, _)| on_bounded(shape, point.pos).is_some())
        {
            *c = *owner;
        }
        true
    });
}

/// Tangencies tied to one of the curve's ends, through a shared point or Coincident
/// constraints. Record them before splitting: keeping the curve ID alone would leave an
/// end tangent on the wrong piece and lose the solver's endpoint tangency equation. Each is
/// recorded by constraint id: the cuts in between can remove constraints (a Point On Curve made
/// redundant at a corner) and shift the indices of those after it.
fn endpoint_tangencies(sk: &Sketch, ci: usize) -> Vec<(String, usize)> {
    let Some((start, end)) = sk.curves.get(ci).and_then(|c| c.kind.ends()) else { return Vec::new() };
    let groups = coincident_points(sk);
    let root = |p: usize| groups.get(p).copied().unwrap_or(p);
    sk.constraints
        .iter()
        .filter_map(|k| {
            let ConstraintKind::Tangent { a, b } = k.kind else { return None };
            let other = if a == ci {
                b
            } else if b == ci {
                a
            } else {
                return None;
            };
            let (a, b) = sk.curves.get(other)?.kind.ends()?;
            let joined = |p| root(p) == root(a) || root(p) == root(b);
            match (joined(start), joined(end)) {
                (true, false) => Some((k.id.clone(), start)),
                (false, true) => Some((k.id.clone(), end)),
                _ => None,
            }
        })
        .collect()
}

/// Follow the original endpoints after the pieces have exchanged geometry to preserve the
/// original curve ID. A tangent on the removed piece goes with it in `remove_curves`.
fn rebind_endpoint_tangencies(sk: &mut Sketch, ci: usize, pieces: &[usize], tangencies: &[(String, usize)]) {
    for (constraint, point) in tangencies {
        let point = *point;
        let owner = pieces.iter().copied().find(|i| sk.curves.get(*i).and_then(|c| c.kind.ends()).is_some_and(|(a, b)| a == point || b == point));
        if let Some(owner) = owner
            && let Some(k) = sk.constraints.iter_mut().find(|k| k.id == *constraint)
            && let ConstraintKind::Tangent { a, b } = &mut k.kind
        {
            if *a == ci {
                *a = owner;
            } else if *b == ci {
                *b = owner;
            }
        }
    }
}

/// Only an explicit, driving attachment makes a sketch point a boundary.
pub(super) fn boundary_points(sk: &Sketch, ci: usize) -> impl Iterator<Item = (usize, Vec2)> {
    sk.constraints.iter().filter_map(move |k| match k.kind {
        ConstraintKind::PointOnCurve { p, c } | ConstraintKind::PointAlong { p, c, .. } | ConstraintKind::Midpoint { p, l: c }
            if c == ci && !k.driven =>
        {
            Some((p, sk.point(p)?))
        }
        _ => None,
    })
}

/// A crossing and a constrained point can mark the same cut. Keep both attachments.
#[derive(Clone, Copy, Debug)]
pub(super) struct Boundary {
    pub(super) parameter: f64,
    pub(super) position: Vec2,
    pub(super) cutter: Option<usize>,
    pub(super) point: Option<usize>,
}

impl Boundary {
    pub(super) fn add_point(cuts: &mut Vec<Self>, parameter: f64, position: Vec2, point: usize) {
        if let Some(cut) = cuts.iter_mut().find(|c| c.position.dist(position) < TOL * 10.0) {
            cut.point.get_or_insert(point);
        } else {
            cuts.push(Self { parameter, position, cutter: None, point: Some(point) });
        }
    }

    /// The two boundaries around the pick in traversal order. A pick on a boundary selects
    /// the following piece. A closed curve wraps and needs two distinct boundaries.
    pub(super) fn around(sorted: &[Self], at: f64, closed: bool) -> [Option<Self>; 2] {
        let next = sorted.partition_point(|cut| cut.parameter <= at);
        let before = next.checked_sub(1).and_then(|i| sorted.get(i));
        let after = sorted.get(next);
        if !closed {
            return [before.copied(), after.copied()];
        }
        if sorted.len() < 2 {
            return [None, None];
        }
        [before.or(sorted.last()).copied(), after.or(sorted.first()).copied()]
    }
}

#[derive(Clone, Debug, Default)]
struct TrimCuts {
    cuts: Vec<Boundary>,
    full: bool,
}

fn trim_cuts(sk: &Sketch, ci: usize, cmd: &str) -> Result<TrimCuts> {
    let Some(sh) = sk.shape(ci) else { return Ok(TrimCuts::default()) };
    let full = sh.is_full();
    let mut cuts: Vec<_> = cut_points(sk, ci, cmd)?
        .into_iter()
        .map(|(parameter, position, cutter)| Boundary { parameter, position, cutter: Some(cutter), point: None })
        .collect();
    for (point, position) in boundary_points(sk, ci) {
        if let Some(parameter) = on_bounded(&sh, position) {
            Boundary::add_point(&mut cuts, parameter, position, point);
        }
    }
    drop_end_cuts(&sh, &mut cuts);
    cuts.sort_by(|a, b| a.parameter.total_cmp(&b.parameter));
    Ok(TrimCuts { cuts, full })
}

/// Break's refusal of a pick (`at`) on a curve with no place to split it at, saying what it needs
/// (#38073). The window shows both sentences in its language, without the part for commands.
pub(super) fn no_break_place(cmd: &str, closed: bool) -> crate::EngineError {
    let why = if closed { BREAK_NEEDS_TWO_PLACES } else { BREAK_NEEDS_A_PLACE };
    bad(cmd, format!("{why}{BREAK_OR_POINTS}"))
}
/// An open curve that nothing crosses and no point is on.
pub const BREAK_NEEDS_A_PLACE: &str = "nothing crosses this curve and no point is on it. Draw a curve across it or put a point on it, then break it";
/// A closed curve with fewer than two such places.
pub const BREAK_NEEDS_TWO_PLACES: &str =
    "a closed curve breaks between two places where another curve crosses it or a point is on it. Add what is missing, then break it";
/// The other way, for commands only.
pub const BREAK_OR_POINTS: &str = " (or give `points` to split it anywhere)";

/// Near-coincident ends are already split and must not leave a zero-length piece.
fn drop_end_cuts(sh: &Shape, cuts: &mut Vec<Boundary>) {
    if sh.is_full() {
        return;
    }
    let (t0, t1) = sh.range();
    let margin = 1e-9 * (t1 - t0);
    let ends = [sh.point(t0), sh.point(t1)];
    cuts.retain(|cut| cut.parameter > t0 + margin && cut.parameter < t1 - margin && ends.iter().all(|p| p.dist(cut.position) >= TOL * 10.0));
}

impl TrimCuts {
    fn around(&self, tq: f64) -> (Vec<Boundary>, bool) {
        let mut cuts: Vec<_> = Boundary::around(&self.cuts, tq, self.full).into_iter().flatten().collect();
        cuts.sort_by(|a, b| a.parameter.total_cmp(&b.parameter));
        (cuts, self.full)
    }
}

/// Cache the curve and its cut positions while the sketch is unchanged. Moving the pointer
/// only looks up the surrounding boundaries, without intersecting the sketch again.
#[derive(Clone, Debug)]
pub struct TrimHover {
    how: TrimHoverOf,
}

#[derive(Clone, Debug)]
enum TrimHoverOf {
    Analytic { sh: Shape, cuts: TrimCuts },
    Freeform(super::sketch_freeform::FreeformTrim),
}

/// The [`TrimHover`] of `curve`. `None` where trim refuses (an infinite curve) or the curve isn't
/// in the sketch: the tool shows the curve.
pub fn trim_hover(sk: &Sketch, curve: &str) -> Option<TrimHover> {
    let ci = sk.curve_index(curve)?;
    let c = sk.curves.get(ci)?;
    if c.infinite || (sk.is_linked_curve(ci) && refuse_unlive(sk, ci, "sketch.trim").is_err()) {
        return None;
    }
    if c.kind.is_freeform() {
        return Some(TrimHover { how: TrimHoverOf::Freeform(super::sketch_freeform::FreeformTrim::new(sk, ci)?) });
    }
    let sh = sk.shape(ci)?;
    Some(TrimHover { how: TrimHoverOf::Analytic { sh, cuts: trim_cuts(sk, ci, "sketch.trim").ok()? } })
}

impl TrimHover {
    /// The piece a trim at `at` takes away, as [`trim_piece`] answers it.
    pub fn piece(&self, at: Vec2) -> Option<Vec<Vec2>> {
        let (sh, cuts) = match &self.how {
            TrimHoverOf::Analytic { sh, cuts } => (sh, cuts),
            TrimHoverOf::Freeform(curve) => return curve.piece(at),
        };
        let tq = sh.param(sh.project(at));
        let (t0, t1) = sh.range();
        let [before, after] = Boundary::around(&cuts.cuts, tq, cuts.full);
        let a = before.map_or(t0, |cut| cut.parameter);
        let b = after.map_or(t1, |cut| cut.parameter);
        let b = if cuts.full && b < a { b + TAU } else { b };
        let n = if matches!(sh, Shape::Line { .. }) { 1 } else { 64 };
        Some((0..=n).map(|i| sh.point(a + (b - a) * f64::from(i) / f64::from(n))).collect())
    }
}

/// The piece of `curve` a trim at `at` takes away, as points along it, for the Trim tool to show
/// under the cursor (#3052): the part between the crossings either side of `at`, as `sketch.trim`
/// cuts it, or the whole curve where nothing crosses it. `None` where trim refuses (an infinite
/// curve) or the curve isn't in the sketch: the tool shows the curve.
pub fn trim_piece(sk: &Sketch, curve: &str, at: Vec2) -> Option<Vec<Vec2>> {
    trim_hover(sk, curve)?.piece(at)
}

/// Trim and extend refuse an offset's output they can't release first: its ends are
/// recomputed from its source curves on every solve, so a new end there would be pulled straight
/// back (the trim reported success and left the curve whole).
fn refuse_offset_ends(sk: &Sketch, ci: usize, what: &str, cmd: &str) -> Result<()> {
    match sk.curves.get(ci).filter(|c| sk.offset_distance(&c.id).is_some()) {
        Some(c) => Err(bad(
            cmd,
            format!(
                "`{}` is an offset, and its ends follow its source curves: {what} the source curves instead, or break the offset association first",
                c.id
            ),
        )),
        None => Ok(()),
    }
}

/// Read a pick point: `[x, y, z]` (world) or `[x, y]` (sketch plane). An object containing `"z"`
/// is parsed strictly as a 3D world point so an invalid `"z"` is never silently dropped.
fn pick_point(v: &Value) -> Option<solidcraft_sketch::WirePick> {
    if v.as_object().is_some_and(|o| o.contains_key("z")) {
        crate::params::vec3(v).map(solidcraft_sketch::WirePick::World)
    } else {
        crate::params::vec3(v).map(solidcraft_sketch::WirePick::World).or_else(|| vec2(v).map(solidcraft_sketch::WirePick::Plane))
    }
}

fn req_pick_point(cmd: &str, p: &Value, k: &str) -> Result<solidcraft_sketch::WirePick> {
    p.get(k).and_then(pick_point).ok_or_else(|| bad(cmd, format!("`{k}` must be a point [x, y] of numbers (each below 1e9 in size)")))
}

/// Resolve a `WirePick` onto the sketch plane for a 2D planar curve.
fn pick_to_plane(s: &Session, p: &Value, cmd: &str, pick: solidcraft_sketch::WirePick) -> Result<Vec2> {
    match pick {
        solidcraft_sketch::WirePick::Plane(v) => Ok(v),
        solidcraft_sketch::WirePick::World(w) => {
            if s.sheet_sketching() {
                return Err(bad(cmd, "a 3D point is not supported on a sheet sketch; give `[x, y]`"));
            }
            let id = sketch_store::target(s, p, cmd)?;
            let plane = s.world_state()?.sketch(id).map(|ss| ss.plane).ok_or_else(|| bad(cmd, "the sketch has no plane"))?;
            Ok(plane.to_local(w))
        }
    }
}

/// Trim the picked piece and release eligible offset extents in the same undo step.
/// The sketch as it is before a cut, when a loft's connectors have to follow the pieces
/// ([`solidcraft_doc::Document::follow_loft_connectors`]).
fn connector_watch(sk: &Sketch, doc: &solidcraft_doc::Document, sketch: Option<u64>) -> Option<(u64, Sketch)> {
    let sketch = sketch.filter(|&id| doc.has_loft_connectors_on(id))?;
    Some((sketch, sk.clone()))
}

/// The ids of the sketch's curves that are not construction: what a corner can use up.
fn drawn_ids(sk: &Sketch) -> Vec<String> {
    sk.curves.iter().filter(|c| !c.construction).map(|c| c.id.clone()).collect()
}

/// A Fillet or Chamfer drew `joins` across corners: the features that list both sides of a corner
/// list its curve too ([`solidcraft_doc::Document::follow_joined_curve`]), so a path, a wall or a
/// sheet along the corner keeps its whole run. `drawn` is [`drawn_ids`] from before the edit.
fn follow_corners(doc: &mut solidcraft_doc::Document, sketch: Option<u64>, drawn: &[String], sk: &Sketch, joins: &[String]) {
    let Some(sketch) = sketch else { return };
    let gone: Vec<String> =
        drawn.iter().filter(|id| sk.curve_index(id).and_then(|i| sk.curves.get(i)).is_none_or(|c| c.construction)).cloned().collect();
    let ends = |ci: usize| sk.curves.get(ci).and_then(|c| c.kind.ends()).and_then(|(a, b)| Some([sk.point(a)?, sk.point(b)?]));
    for new in joins {
        let Some(ci) = sk.curve_index(new) else { continue };
        let Some(at) = ends(ci) else { continue };
        let sides = at.map(|p| {
            (0..sk.curves.len())
                .filter(|&i| i != ci && ends(i).is_some_and(|e| e.iter().any(|q| q.dist(p) <= ENDPOINT_JOIN)))
                .filter_map(|i| sk.curves.get(i).filter(|c| !c.construction).map(|c| c.id.clone()))
                .collect::<Vec<_>>()
        });
        let [a, b] = &sides;
        doc.follow_joined_curve(sketch, [a, b], &gone, new);
    }
}

fn follow_cut(doc: &mut solidcraft_doc::Document, watch: Option<(u64, Sketch)>, after: &Sketch) {
    if let Some((sketch, before)) = watch {
        doc.follow_loft_connectors(sketch, &before, after);
    }
}

/// The patterns of `before` that a command's edit released while copies of them stay (#39672).
pub(super) fn released_patterns(s: &Session, p: &Value, cmd: &str, before: &[solidcraft_sketch::SketchPattern]) -> Result<Vec<String>> {
    if before.is_empty() {
        return Ok(Vec::new());
    }
    Ok(sketch_store::read_for_command(s, p, cmd)?.patterns_released_since(before))
}

fn trim(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.trim";
    let pick = req_pick_point(cmd, p, "at")?;
    let model_edit = !s.sheet_sketching();
    // A drawn 3D line or arc trims in 3D against other wires and plane curves (#25678).
    if model_edit
        && let Some(wire) = str_(p, "curve")
        && sketch_store::read(&s.doc, sketch_store::target(s, p, cmd)?)?.wire_index(wire).is_some()
    {
        let (out, info, warnings) = super::sketch_3d::trim_drawn(s, p, cmd, wire, pick)?;
        return reply(
            cmd,
            TrimResult { result: out, sketch: info, released_patterns: Vec::new(), warnings, created: None, param_warnings: Vec::new() },
        );
    }
    let at = pick_to_plane(s, p, cmd, pick)?;
    if let Some(done) = trim_whole_projection(s, p, at, cmd)? {
        return Ok(done);
    }
    let sketch = if model_edit { Some(sketch_store::target(s, p, cmd)?) } else { None };
    let mut cuts = Vec::new();
    let on_lines = cut_notes::Watch::of(s, sketch);
    let (mut patterns, mut warnings) = (Vec::new(), Vec::new());
    let live_driven = measured_now(s);
    let (out, info) = edit(s, p, cmd, false, |sk, doc| {
        patterns.clone_from(&sk.patterns);
        let whole = on_lines.sketch(sk, doc);
        let ci = live_curve_arg(sk, p, cmd)?;
        let ci = detach_linked(sk, ci, cmd)?;
        let (ci, released) = release_trim_offsets(sk, &mut TrimDoc::Edit(doc, sketch), live_driven.as_ref(), ci, at, cmd)?;
        let watch = connector_watch(sk, doc, sketch);
        let cut = sk.curves.get(ci).map(|c| c.id.clone()).unwrap_or_default();
        let before_ids = curve_ids(sk);
        let (out, _) = remove_piece(sk, ci, at, cmd)?;
        if let Some(sketch) = sketch
            && let Some(pieces) = cut_pieces(sk, &cut, &before_ids)
        {
            doc.follow_split_curve(sketch, &cut, &pieces);
            cuts.push((cut, pieces));
            warnings = on_lines.follow(doc, whole.as_ref(), sk, &cuts);
        }
        follow_cut(doc, watch, sk);
        Ok(out.released(released))
    })?;
    if let Some(sketch) = sketch {
        super::sketch_project::follow_split_links(s, sketch, &cuts)?;
    }
    if model_edit {
        // The edit has stored the sketch: only now are the parameters of its lost dimensions unused.
        s.doc_mut().prune_model_params_without_users();
    }
    let follows = match &out {
        TrimOutcome::Trimmed { trimmed, .. } => source_of(s, p, cmd, trimmed),
        _ => None,
    };
    let released_patterns = released_patterns(s, p, cmd, &patterns)?;
    reply(cmd, TrimResult { result: out.following(follows), sketch: info, released_patterns, warnings, created: None, param_warnings: Vec::new() })
}

/// A trim of a projected curve that nothing crosses takes all of it, as Delete does (#8979): the
/// link stays for its other edges and leaves this one out. `None` when the curve is not such a
/// curve, and the trim goes on.
fn trim_whole_projection(s: &mut Session, p: &Value, at: Vec2, cmd: &str) -> Result<Option<Value>> {
    let Some(id) = str_(p, "curve") else { return Ok(None) };
    let Ok(sketch) = sketch_store::target(s, p, cmd) else { return Ok(None) };
    let Ok(sk) = sketch_store::read(&s.doc, sketch) else { return Ok(None) };
    let Some(ci) = sk.curve_index(id) else { return Ok(None) };
    if !sk.is_linked_curve(ci) || refuse_unlive(sk, ci, cmd).is_err() || sk.curves.get(ci).is_some_and(|c| c.infinite) {
        return Ok(None);
    }
    let Some(sh) = sk.shape(ci) else { return Ok(None) };
    if !trim_cuts(sk, ci, cmd)?.around(sh.param(sh.project(at))).0.is_empty() {
        return Ok(None);
    }
    let mut delete = p.clone();
    if let Some(o) = delete.as_object_mut() {
        o.remove("curve");
        o.remove("at");
        o.insert("entities".into(), Value::from(vec![id.to_string()]));
        o.insert("preserve_projection_link".into(), Value::Bool(true));
    }
    let done = super::sketch::sketch_delete(s, &delete)?;
    let sketch = done.get("sketch").cloned().unwrap_or(Value::Null);
    let result = TrimOutcome::Deleted { deleted: id.to_string(), offset_released: Vec::new() };
    let released_patterns = crate::params::string_list_or_default(&done, "released_patterns");
    reply(cmd, TrimResult { result, sketch, released_patterns, warnings: Vec::new(), created: None, param_warnings: Vec::new() }).map(Some)
}

/// Which family of curve an offset Trim can release: lines, or circles and arcs (round).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Released {
    Line,
    Round,
}

fn released_family(kind: &CurveKind) -> Option<Released> {
    match kind {
        CurveKind::Line { .. } => Some(Released::Line),
        CurveKind::Circle { .. } | CurveKind::Arc { .. } => Some(Released::Round),
        _ => None,
    }
}

/// Document access for `release_trim_offsets`: real edits also freeze downstream
/// `ProfileSel::OffsetBoundaries` references before breaking topology-aware offsets; dry-run
/// previews only read parameters.
enum TrimDoc<'a> {
    Preview(&'a solidcraft_doc::Document),
    Edit(&'a mut solidcraft_doc::Document, Option<u64>),
}

impl TrimDoc<'_> {
    fn as_ref(&self) -> &solidcraft_doc::Document {
        match self {
            Self::Preview(doc) => doc,
            Self::Edit(doc, _) => doc,
        }
    }

    fn freeze_target(&mut self) -> Option<(&mut solidcraft_doc::Document, u64)> {
        match self {
            Self::Edit(doc, Some(sketch)) => Some((doc, *sketch)),
            _ => None,
        }
    }
}

/// Drop the distance dimensions of released free-form offset outputs and unfix points no
/// remaining offset pins.
fn release_free_offset_outputs(sk: &mut Sketch, outputs: &std::collections::BTreeSet<String>) {
    sk.constraints.retain(|c| !matches!(&c.kind, ConstraintKind::OffsetDistance { output, .. } if outputs.contains(output)));
    let points: std::collections::BTreeSet<usize> = sk.curves.iter().filter(|c| outputs.contains(&c.id)).flat_map(|c| c.kind.point_ids()).collect();
    for i in points {
        if i != 0
            && sk.points.get(i).is_some_and(|p| p.link.is_none())
            && sk.offset_pinned_point_curve(i).is_none()
            && let Some(p) = sk.points.get_mut(i)
        {
            p.fixed = false;
        }
    }
}

/// Release an ordinary (non-topology) analytic offset association at `index`, detaching any
/// arc or circle centres it shares with curves outside its outputs and unfixing its own points.
fn break_ordinary_offset(sk: &mut Sketch, index: usize, cmd: &str) -> Result<Vec<String>> {
    if index >= sk.offsets.len() {
        return Err(bad(cmd, "missing offset association"));
    }
    let record = sk.offsets.remove(index);
    let centres = record
        .outputs
        .iter()
        .filter_map(|id| sk.curve_index(id).and_then(|i| sk.curves.get(i)))
        .filter_map(|curve| match curve.kind {
            CurveKind::Circle { c, .. } | CurveKind::Arc { c, .. } => Some(c),
            _ => None,
        })
        .collect::<std::collections::BTreeSet<_>>();
    for centre in centres {
        let shared = centre == 0 || sk.curves.iter().any(|c| !record.outputs.contains(&c.id) && c.kind.uses(centre));
        if !shared {
            continue;
        }
        let position = sk.point(centre).ok_or_else(|| bad(cmd, "missing offset centre"))?;
        let detached = sk.add_point(position, None)?;
        for curve in &mut sk.curves {
            if record.outputs.contains(&curve.id) {
                match &mut curve.kind {
                    CurveKind::Circle { c, .. } | CurveKind::Arc { c, .. } if *c == centre => *c = detached,
                    _ => {}
                }
            }
        }
    }
    sk.constraints.retain(|c| !matches!(&c.kind, ConstraintKind::OffsetDistance { output, .. } if record.outputs.contains(output)));
    for id in &record.outputs {
        if let Some(curve) = sk.curve_index(id).and_then(|i| sk.curves.get(i)) {
            let points = curve.kind.point_ids();
            for i in points {
                if i != 0
                    && sk.curves.iter().all(|c| !c.kind.uses(i) || record.outputs.contains(&c.id))
                    && let Some(p) = sk.points.get_mut(i)
                {
                    p.fixed = false;
                }
            }
        }
    }
    Ok(record.outputs)
}

/// Whether an analytic offset with corner rounds still refreshes after a trial trim on `trial`.
fn round_offset_survives(trial: &Sketch, offset: &solidcraft_sketch::OffsetChain) -> bool {
    let mut single = trial.clone();
    single.offsets = vec![offset.clone()];
    single.freeform_offsets.clear();
    single.freeform_chain_offsets.clear();
    single.constraints.retain(|c| !matches!(&c.kind, ConstraintKind::OffsetDistance { output, .. } if !offset.owns_output(output)));
    single.refresh_offsets().is_ok()
}

/// Source lines, circles and arcs and their offsets can have independent ends. Materialize the
/// affected offsets before Trim, retaining their original driving distance parameters as
/// point-line dimensions (lines) or nested circle-circle gaps (circles and arcs, #7390). Without
/// a dimension, the stored distance stays a fixed distance. Trimming a piece of an offset's
/// copy releases the whole copy (#8074), as a fillet at its corner does: a copy made from several
/// lines and arcs, mixed or not, or from one line, circle or arc. Trimming a source releases its
/// offsets when they are all lines or all round; a source in a chain mixing lines with arcs keeps
/// its offset's association, unless the trim removes the whole curve or breaks a corner round: an
/// association cannot outlive its source (#26522, #32822). Gives the curve's position too, found
/// again by its id: the solve takes away the corner arcs an offset has no room for any more, which
/// renumbers the curves after them.
fn release_trim_offsets(
    sk: &mut Sketch,
    doc: &mut TrimDoc<'_>,
    live_driven: Option<&std::collections::BTreeMap<String, solidcraft_doc::expr::Value>>,
    ci: usize,
    at: Vec2,
    cmd: &str,
) -> Result<(usize, Vec<String>)> {
    let Some(curve) = sk.curves.get(ci) else { return Ok((ci, Vec::new())) };
    if curve.infinite || sk.is_linked_curve(ci) {
        return Ok((ci, Vec::new()));
    }
    let id = curve.id.clone();
    let found = |sk: &Sketch| sk.curve_index(&id).ok_or_else(|| bad(cmd, format!("`{id}` is a corner its offset has no room for any more")));
    let kind = curve.kind.clone();
    let mut released = Vec::new();
    let mut materialized = false;
    let materialize = |sk: &mut Sketch, doc: &solidcraft_doc::Document, materialized: &mut bool| -> Result<()> {
        if *materialized {
            return Ok(());
        }
        // A parameter edit may have changed the evaluated source or offset distance without
        // rewriting stored points; materialize the current solved geometry before releasing.
        let report = solve_current(sk, doc, live_driven)?;
        if !report.keeps_orientation() {
            return Err(bad(cmd, unsolved(&report, "cannot release an offset with conflicting dimensions")));
        }
        sketch_store::checked(sk)?;
        *materialized = true;
        Ok(())
    };
    // A trimmed chain offset's source: release every matching association so its curves stay as
    // ordinary geometry and the dimension that drove them goes (#12294, #32822).
    if sk.freeform_chain_offsets.iter().any(|record| record.sources.iter().any(|(source, _)| source == &id)) {
        materialize(sk, doc.as_ref(), &mut materialized)?;
        let mut chain_released = std::collections::BTreeSet::new();
        sk.freeform_chain_offsets.retain(|record| {
            if record.sources.iter().any(|(source, _)| source == &id) {
                chain_released.extend(record.outputs.iter().cloned());
                false
            } else {
                true
            }
        });
        release_free_offset_outputs(sk, &chain_released);
        released.extend(chain_released);
    }
    // A certified free-form offset's source (ellipse, conic, or closed spline): trim removes or
    // replaces the source curve, so release every offset following it into ordinary geometry.
    if sk.freeform_offsets.iter().any(|record| record.source == id) {
        materialize(sk, doc.as_ref(), &mut materialized)?;
        let mut freeform_released = std::collections::BTreeSet::new();
        sk.freeform_offsets.retain(|record| {
            if record.source == id {
                freeform_released.insert(record.output.clone());
                false
            } else {
                true
            }
        });
        release_free_offset_outputs(sk, &freeform_released);
        released.extend(freeform_released);
    }
    if released_family(&kind).is_none() {
        released.sort();
        released.dedup();
        return Ok((found(sk)?, released));
    }
    // Release every topology-aware convex offset referencing this curve (e.g., symmetric or
    // repeated offsets on the same outline) before checking ordinary analytic offsets (#32822).
    let matching_topology = |sk: &Sketch| -> Option<String> {
        sk.offsets
            .iter()
            .find_map(|r| {
                r.topology.as_ref().filter(|t| {
                    t.id == id
                        || t.roles.iter().any(|role| role.output == id)
                        || r.sources.iter().any(|(source, _)| source == &id)
                        || r.outputs.iter().any(|out| out == &id)
                })
            })
            .map(|t| t.id.clone())
    };
    for _ in 0..sk.offsets.len() {
        let Some(association) = matching_topology(sk) else { break };
        materialize(sk, doc.as_ref(), &mut materialized)?;
        if let Some((target_doc, sketch)) = doc.freeze_target() {
            freeze_offset_profiles(target_doc, sketch, sk, &association, cmd)?;
        }
        let Some(curves) = sk.break_offset_topology(&id)? else { break };
        released.extend(curves);
    }
    let has_analytic_source = sk.offsets.iter().any(|offset| offset.topology.is_none() && offset.sources.iter().any(|(source, _)| source == &id));
    // Nothing crosses the picked curve: the trim takes all of it. Clear offsets on the trial copy
    // so nested outputs can simulate their cut without tripping `refuse_offset_ends`.
    let (deletes, trial_after) = if has_analytic_source {
        let mut trial = sk.clone();
        trial.offsets.clear();
        trial.freeform_offsets.clear();
        trial.freeform_chain_offsets.clear();
        let ci = found(sk)?;
        match remove_piece(&mut trial, ci, at, cmd) {
            Ok((TrimOutcome::Deleted { .. }, _)) => (true, None),
            Ok(_) => (false, Some(trial)),
            Err(_) => (false, None),
        }
    } else {
        (false, None)
    };
    // An analytic offset with corner rounds (#8107) has more outputs than sources, so it cannot be
    // materialized as 1-to-1 parallel/concentric constraints. Release it into free geometry when
    // the trim removes its source or detaches a corner where a round sits.
    let broken_rounds: Vec<usize> = sk
        .offsets
        .iter()
        .enumerate()
        .filter_map(|(i, offset)| {
            let of_source = offset.sources.iter().any(|(source, _)| source == &id);
            (offset.topology.is_none()
                && offset.outputs.len() > offset.sources.len()
                && of_source
                && (deletes || trial_after.as_ref().is_some_and(|trial| !round_offset_survives(trial, offset))))
            .then_some(i)
        })
        .collect();
    if !broken_rounds.is_empty() {
        materialize(sk, doc.as_ref(), &mut materialized)?;
        for index in broken_rounds.into_iter().rev() {
            released.extend(break_ordinary_offset(sk, index, cmd)?);
        }
    }
    let family = |id: &String| sk.curve_index(id).and_then(|ci| sk.curves.get(ci)).and_then(|c| released_family(&c.kind));
    let line_or_arc = |id: &String| {
        sk.curve_index(id).and_then(|i| sk.curves.get(i)).is_some_and(|c| matches!(c.kind, CurveKind::Line { .. } | CurveKind::Arc { .. }))
    };
    let affected: Vec<usize> = sk
        .offsets
        .iter()
        .enumerate()
        .filter_map(|(i, offset)| {
            let one_family = offset.sources.first().and_then(|(first, _)| family(first)).is_some_and(|kind| {
                offset.sources.iter().zip(&offset.outputs).all(|((source, _), output)| family(source) == Some(kind) && family(output) == Some(kind))
            });
            let of_source = offset.sources.iter().any(|(source, _)| source == &id);
            let of_copy = offset.outputs.contains(&id);
            let lines_and_arcs = offset.outputs.iter().all(line_or_arc) && offset.sources.iter().all(|(source, _)| line_or_arc(source));
            (offset.topology.is_none()
                && offset.sources.len() == offset.outputs.len()
                && ((one_family && (of_source || (of_copy && offset.sources.len() == 1))) || ((of_copy || (of_source && deletes)) && lines_and_arcs)))
                .then_some(i)
        })
        .collect();
    released.extend(release_offsets(sk, doc.as_ref(), live_driven, affected, &|_| false, cmd)?);
    released.sort();
    released.dedup();
    Ok((found(sk)?, released))
}

/// Release the offset associations at `affected` (indices into `sk.offsets`) into ordinary
/// curves that still follow their sources: each line stays parallel to its source at the
/// offset's distance, as a point-line dimension, and each arc keeps its source's centre with the
/// gap between their radii dimensioned. The dimensions keep the offset's driving parameter;
/// without one, the stored distance stays a fixed distance. A convex offset (one with a
/// topology) pairs each source with its role's curve; a corner round its inset has used up
/// (a retired role) leaves the two lines on either side meeting at a sharp corner, whose two
/// points are held together (#34674). An outer end or a tangent joint that other geometry is joined
/// to stays straight across from its source's end (see [`hold_across`]); `add_line` says whether a
/// construction line may hold the end with this point id. The two ends of an offset with free ends
/// stay free.
fn release_offsets(
    sk: &mut Sketch,
    doc: &solidcraft_doc::Document,
    live_driven: Option<&std::collections::BTreeMap<String, solidcraft_doc::expr::Value>>,
    mut affected: Vec<usize>,
    add_line: &dyn Fn(&str) -> bool,
    cmd: &str,
) -> Result<Vec<String>> {
    affected.sort_unstable();
    affected.dedup();
    if affected.is_empty() {
        return Ok(Vec::new());
    }
    let report = solve_current(sk, doc, live_driven)?;
    if !report.keeps_orientation() {
        return Err(bad(cmd, unsolved(&report, "cannot release an offset with conflicting dimensions")));
    }
    let mut released = Vec::new();
    // The freed ends to hold, whether another curve shares the point (else one is only held
    // coincident with it), and whether the offset kept it fixed (not when the solve placed it).
    let mut across: Vec<(OffsetEnd, bool, bool)> = Vec::new();
    for index in affected.into_iter().rev() {
        let ends = sk.offset_sliding_ends(index);
        let record = sk.offsets.remove(index);
        let dimension = sk
            .constraints
            .iter()
            .find(|c| {
                matches!(&c.kind,
            ConstraintKind::OffsetDistance { output, .. } if record.owns_output(output))
            })
            .cloned();
        let value = match dimension.as_ref().map(|c| &c.kind) {
            Some(ConstraintKind::OffsetDistance { value, .. }) => value.abs(),
            _ => record.distance.abs(),
        };
        let kept_param = dimension.as_ref().filter(|c| c.kind.value().is_none_or(|v| v >= 0.0)).and_then(|c| c.param.clone());
        sk.constraints.retain(|c| !matches!(&c.kind, ConstraintKind::OffsetDistance { output, .. } if record.owns_output(output)));
        // The offset alone held its curves' ends, so they come free also where other geometry is
        // joined to them: left fixed, they would contradict the distance once it changes (#35955).
        // An arc's centre is its source's too, and stays as the source has it.
        let mut pinned = vec![false; sk.points.len()];
        sk.mark_offset_pinned_points(&mut pinned);
        let was_fixed: Vec<bool> = sk.points.iter().map(|p| p.fixed).collect();
        for output in &record.outputs {
            let target = sk.curve_index(output).ok_or_else(|| bad(cmd, "missing offset line"))?;
            let Some(kind) = sk.curves.get(target).map(|c| c.kind.clone()) else { continue };
            for i in kind.point_ids() {
                let an_end = kind.ends().is_some_and(|(a, b)| i == a || i == b);
                let free = if an_end {
                    !pinned.get(i).copied().unwrap_or(false) && sk.points.get(i).is_some_and(|p| p.link.is_none() && p.exprs.is_none())
                } else {
                    sk.curves.iter().all(|c| !c.kind.uses(i) || record.outputs.contains(&c.id))
                };
                if i != 0
                    && free
                    && let Some(point) = sk.points.get_mut(i)
                {
                    point.fixed = false;
                }
            }
        }
        let joints = coincident_points(sk);
        for end in ends {
            if end.end == 0 || sk.points.get(end.end).is_none_or(|p| p.fixed) {
                continue;
            }
            let (mut shared, mut joined) = (false, false);
            for c in sk.curves.iter().filter(|c| !record.outputs.contains(&c.id)) {
                shared |= c.kind.uses(end.end);
                joined |= c.kind.point_ids().iter().any(|p| joints.get(*p) == joints.get(end.end));
            }
            if joined {
                across.push((end, shared, was_fixed.get(end.end).copied().unwrap_or(false)));
            }
        }
        let pairs: Vec<(&String, &String)> = match &record.topology {
            Some(topology) => {
                for role in topology.roles.iter().filter(|role| role.retired) {
                    if let (Some(p), Some(q)) = (sk.point_index(&role.start), sk.point_index(&role.end))
                        && p != q
                    {
                        add_c(sk, ConstraintKind::Coincident { p, q })?;
                    }
                }
                record
                    .sources
                    .iter()
                    .zip(&topology.roles)
                    .filter(|(_, role)| !role.retired)
                    .map(|((source, _), role)| (source, &role.output))
                    .collect()
            }
            None => record.sources.iter().zip(&record.outputs).map(|((source, _), output)| (source, output)).collect(),
        };
        for (index, (source, output)) in pairs.into_iter().enumerate() {
            let source = sk.curve_index(source).ok_or_else(|| bad(cmd, "missing offset source"))?;
            let target = sk.curve_index(output).ok_or_else(|| bad(cmd, "missing offset line"))?;
            let kind = match sk.curves.get(target).map(|c| &c.kind) {
                Some(CurveKind::Arc { .. } | CurveKind::Circle { .. }) => ConstraintKind::CircleCircleDistance {
                    a: source,
                    b: target,
                    value,
                    circles: TwoCircles::Nested,
                    axis: solidcraft_sketch::LinearAxis::Aligned,
                },
                Some(CurveKind::Line { a: p, .. }) => {
                    let p = *p;
                    if !sk.constraints.iter().any(|c| {
                        matches!(c.kind,
                        ConstraintKind::Parallel { a, b } if (a == source && b == target) || (a == target && b == source))
                    }) {
                        add_c(sk, ConstraintKind::Parallel { a: source, b: target })?;
                    }
                    ConstraintKind::PointLineDistance { p, l: source, value }
                }
                _ => return Err(bad(cmd, "only offset lines, circles and arcs can be released")),
            };
            let id = sk.add_constraint(kind.clone(), kept_param.clone())?;
            if let Some(dimension) = &dimension
                && let Some(added) = sk.constraints.iter_mut().find(|c| c.id == id)
            {
                let mut kept = dimension.clone();
                kept.id = if index == 0 { dimension.id.clone() } else { id };
                kept.param = kept_param.clone();
                kept.kind = kind;
                *added = kept;
            }
        }
        released.extend(record.outputs);
    }
    for (end, shared, was_fixed) in across {
        // A shared end that can't be held stays as the offset left it: where it was fixed, a
        // refused distance is better than an end that slides without a word.
        let add_line = shared && sk.points.get(end.end).is_some_and(|p| add_line(&p.id));
        if !hold_across(sk, end, add_line)?
            && shared
            && was_fixed
            && let Some(point) = sk.points.get_mut(end.end)
        {
            point.fixed = true;
        }
    }
    released.sort();
    Ok(released)
}

/// Hold the end of a released offset straight across from its source's end, where the offset had
/// it, so that it does not slide along its curve when the distance changes (#35955): the line that
/// already joins the two ends is made perpendicular to the source (to an arc: through its centre),
/// else, with `add_line`, a new construction line is. An end that other geometry places already
/// gets nothing. False when the end is not held.
fn hold_across(sk: &mut Sketch, end: OffsetEnd, add_line: bool) -> Result<bool> {
    let joints = coincident_points(sk);
    let joint = |p: usize| joints.get(p).copied().unwrap_or(p);
    let ends = (joint(end.from), joint(end.end));
    let joining = sk.curves.iter().position(|c| match c.kind {
        CurveKind::Line { a, b } => (joint(a), joint(b)) == ends || (joint(b), joint(a)) == ends,
        _ => false,
    });
    let mut held = sk.clone();
    let line = match joining {
        Some(line) => line,
        None if add_line => {
            let line = held.add_line_pts(end.from, end.end, None)?;
            if let Some(c) = held.curves.get_mut(line) {
                c.construction = true;
            }
            line
        }
        None => return Ok(false),
    };
    let across = ConstraintKind::Perpendicular { a: end.source, b: line };
    if solidcraft_sketch::kind_residual(&held, &across) > solidcraft_sketch::CONSISTENT {
        return Ok(false);
    }
    add_c(&mut held, across)?;
    if dof_now(&held) < dof_now(sk) {
        *sk = held;
    }
    Ok(true)
}

/// Whether the sketch already holds point `m` at the middle of line `l`, though no constraint says
/// so: adding that Midpoint takes away no degree of freedom (a center rectangle's centre, held on
/// one diagonal, is the other's middle too because the diagonals bisect each other).
fn middle_implied(sk: &Sketch, m: usize, l: usize) -> bool {
    let mut with = sk.clone();
    add_c(&mut with, ConstraintKind::Midpoint { p: m, l }).is_ok() && dof_now(&with) == dof_now(sk)
}

/// Points held at the middle of line `ci`: `release_extent` drops that hold, so a cut there
/// remembers them (a center rectangle's centre on its first diagonal).
fn held_midpoints(sk: &Sketch, ci: usize) -> Vec<usize> {
    sk.constraints
        .iter()
        .filter_map(|k| match k.kind {
            ConstraintKind::Midpoint { p, l } if l == ci => Some(p),
            _ => None,
        })
        .collect()
}

/// A point a Midpoint constraint holds at `at`, on a line `on` accepts.
fn held_middle(sk: &Sketch, at: Vec2, on: impl Fn(usize) -> bool) -> Option<usize> {
    sk.constraints.iter().find_map(|k| match k.kind {
        ConstraintKind::Midpoint { p, l } if on(l) && sk.point(p).is_some_and(|q| q.dist(at) < TOL * 10.0) => Some(p),
        _ => None,
    })
}

/// A line other than `ci` that holds a point at `at` at its middle.
fn middle_holder(sk: &Sketch, at: Vec2, ci: usize) -> Option<usize> {
    sk.constraints.iter().find_map(|k| match k.kind {
        ConstraintKind::Midpoint { p, l } if l != ci && sk.point(p).is_some_and(|q| q.dist(at) < TOL * 10.0) => Some(l),
        _ => None,
    })
}

/// Hold the new point `pi` that `cutter` cut a line at. A cut on a point already held there ends
/// the pieces on that point instead, with no second point: the point to put in place of `pi` is
/// returned. `midpoints` are the points held at the cut line's middle before `release_extent`
/// (`held_midpoints`), and `before` the sketch as it was then.
fn hold_cut(sk: &mut Sketch, before: Option<&Sketch>, midpoints: &[usize], pi: usize, boundary: Boundary) -> Result<Option<usize>> {
    let Some(cutter) = boundary.cutter else { return Ok(boundary.point) };
    if let Some(p) = boundary.point
        && !midpoints.contains(&p)
        // A cutter endpoint already supplies a Coincident via pin(). Keep the two
        // endpoints independently addressable, as for any other endpoint crossing.
        && !sk.curves.get(cutter).and_then(|c| c.kind.ends()).is_some_and(|(a, b)| p == a || p == b)
    {
        if !sk.constraints.iter().any(|k| !k.driven && k.kind == ConstraintKind::PointOnCurve { p, c: cutter }) {
            pin(sk, p, cutter)?;
        }
        return Ok(Some(p));
    }
    let Some(at) = sk.point(pi) else { return Ok(None) };
    // The cutter's middle, held there, is taken as its ends are (`pin`).
    if let Some(m) = held_middle(sk, at, |l| l == cutter) {
        return Ok(Some(m));
    }
    let Some(m) = midpoints.iter().copied().find(|m| sk.point(*m).is_some_and(|q| q.dist(at) < TOL * 10.0)) else {
        pin(sk, pi, cutter)?;
        return Ok(None);
    };
    // The cut line's middle: it moves to the cutter's middle when the sketch makes it that too (a
    // center rectangle's diagonals bisect each other), else it stays on the cutter. A cutter
    // whose middle is there only by chance gets no hold it never had.
    let middle = match sk.curves.get(cutter).map(|c| &c.kind) {
        Some(CurveKind::Line { a, b }) => sk.point(*a).zip(sk.point(*b)).map(|(a, b)| (a + b) * 0.5),
        _ => None,
    };
    let implied = match before {
        Some(was) if middle.is_some_and(|q| q.dist(at) < TOL * 10.0) => middle_implied(was, m, cutter),
        _ => false,
    };
    if implied {
        add_c(sk, ConstraintKind::Midpoint { p: m, l: cutter })?;
    } else {
        pin(sk, m, cutter)?;
    }
    Ok(Some(m))
}

/// Remove the piece of curve `ci` around `at`: between the nearest intersections on either
/// side, including points held on the curve, or the whole curve without boundaries. Returns what `sketch.trim` reports and the
/// removed piece as a polyline.
fn remove_piece(sk: &mut Sketch, ci: usize, at: Vec2, cmd: &str) -> Result<(TrimOutcome, Vec<Vec2>)> {
    loosen_along(sk, ci);
    let id = sk.curves.get(ci).map(|c| c.id.clone()).unwrap_or_default();
    if sk.curves.get(ci).is_some_and(|c| c.infinite) {
        return Err(bad(cmd, "an infinite line has no ends to trim back to: make it a normal line first"));
    }
    if sk.curves.get(ci).is_some_and(|c| c.kind.is_freeform()) {
        let whole = sk.polyline(ci);
        let r = super::sketch_freeform::trim_or_break(sk, ci, at, true, cmd)?;
        let removed = match r.get("removed").and_then(Value::as_array) {
            Some(pts) => pts.iter().filter_map(|q| Some(Vec2::new(q.get(0)?.as_f64()?, q.get(1)?.as_f64()?))).collect(),
            None => whole,
        };
        let pieces = r.get("curves").and_then(strings);
        return Ok((TrimOutcome::Freeform { trimmed: id, pieces, offset_released: Vec::new() }, removed));
    }
    let sh = sk.shape(ci).ok_or_else(|| bad(cmd, "curve"))?;
    let tq = sh.param(sh.project(at));
    let (cuts, full) = trim_cuts(sk, ci, cmd)?.around(tq);
    if cuts.is_empty() {
        // Nothing crosses it: the whole curve goes.
        let removed = sk.polyline(ci);
        sk.remove_curves(&[ci]);
        return Ok((TrimOutcome::Deleted { deleted: id, offset_released: Vec::new() }, removed));
    }
    refuse_offset_ends(sk, ci, "trim", cmd)?;
    // For parallel lines, any point on the output measures the same normal distance.
    // Move an endpoint witness to the surviving piece before removing its old endpoint.
    let witnesses: Vec<String> = sk
        .constraints
        .iter()
        .filter_map(|dimension| {
            let ConstraintKind::PointLineDistance { p, l, .. } = dimension.kind else { return None };
            let ends = sk.curves.get(ci).and_then(|c| c.kind.ends())?;
            let line = matches!(sk.curves.get(ci)?.kind, CurveKind::Line { .. });
            (line
                && (p == ends.0 || p == ends.1)
                && sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Parallel { a, b } if (a == ci && b == l) || (a == l && b == ci))))
            .then(|| dimension.id.clone())
        })
        .collect();
    // Points held at the middle of the trimmed line (a center rectangle's centre on its first
    // diagonal): `release_extent` drops that hold, so remember them for the cuts below.
    let midpoints = held_midpoints(sk, ci);
    // The sketch as it was, for `middle_implied`: only needed when a midpoint can be cut.
    let before = (!midpoints.is_empty()).then(|| sk.clone());
    release_extent(sk, ci);
    let tangencies = endpoint_tangencies(sk, ci);
    let ts: Vec<f64> = cuts.iter().map(|c| c.parameter).collect();
    let (pieces, pts) = split_at(sk, ci, &ts, cmd)?;
    // The piece containing tq.
    let k = if full {
        let (a, b) = (ts[0], ts[1]);
        if tq >= a && tq < b { 0 } else { 1 }
    } else {
        ts.iter().filter(|t| **t <= tq).count()
    };
    // A cut on a point already held there ends the piece on that point: no second point.
    let mut welds: Vec<(usize, usize)> = Vec::new();
    for (pi, c) in pts.iter().zip(&cuts) {
        if let Some(m) = hold_cut(sk, before.as_ref(), &midpoints, *pi, *c)? {
            welds.push((*pi, m));
        }
    }
    let gone = pieces.get(k).copied().ok_or_else(|| bad(cmd, "piece"))?;
    let keep: Vec<usize> = pieces.iter().copied().filter(|x| *x != gone).collect();
    // The original curve keeps its id (and constraints): swap geometry into it if needed.
    let gone = match keep.first() {
        Some(&other) if gone == ci => {
            let ka = sk.curves.get(ci).map(|c| c.kind.clone());
            let kb = sk.curves.get(other).map(|c| c.kind.clone());
            if let (Some(ka), Some(kb)) = (ka, kb) {
                if let Some(c) = sk.curves.get_mut(ci) {
                    c.kind = kb;
                }
                if let Some(c) = sk.curves.get_mut(other) {
                    c.kind = ka;
                }
            }
            other
        }
        _ => gone,
    };
    rebind_endpoint_tangencies(sk, ci, &pieces, &tangencies);
    let keep: Vec<usize> = pieces.iter().copied().filter(|x| *x != gone).collect();
    for &(from, to) in &welds {
        for piece in &keep {
            if let Some(c) = sk.curves.get_mut(*piece) {
                c.kind.map_points(&|p| if p == from { to } else { p });
            }
        }
    }
    rebind_attached_points(sk, ci, &keep);
    tie(sk, &keep)?;
    if let Some((a, _)) = sk.curves.get(ci).and_then(|c| c.kind.ends()) {
        for dimension in &mut sk.constraints {
            if witnesses.contains(&dimension.id)
                && let ConstraintKind::PointLineDistance { p, .. } = &mut dimension.kind
            {
                *p = a;
            }
        }
    }
    let removed = sk.polyline(gone);
    sk.remove_curves(&[gone]);
    Ok((TrimOutcome::Trimmed { trimmed: id, offset_released: Vec::new(), follows: None }, removed))
}

/// Most crossings one `sketch.trim.path` trims (each one splits a curve, so this also caps the
/// work a hostile path can ask for).
const MAX_PATH_TRIMS: usize = 500;

/// The first place along `path` after `after` (segment, parameter along it) where the path
/// crosses a curve that a trim may change: (segment, parameter, curve, the crossing point). Crossings are found on the
/// curves' display polylines; the trim projects them onto the exact curve.
fn next_crossing(sk: &Sketch, path: &[Vec2], after: (usize, f64)) -> Option<(usize, f64, usize, Vec2)> {
    let bounds = |pts: &[Vec2]| {
        pts.iter().fold((Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY)), |(lo, hi), q| {
            (Vec2::new(lo.x.min(q.x), lo.y.min(q.y)), Vec2::new(hi.x.max(q.x), hi.y.max(q.y)))
        })
    };
    let trimmable: Vec<(usize, Vec<Vec2>, (Vec2, Vec2))> = (0..sk.curves.len())
        .filter(|ci| curve_ok(sk, *ci))
        .map(|ci| {
            let poly = sk.polyline(ci);
            let b = bounds(&poly);
            (ci, poly, b)
        })
        .collect();
    for (si, w) in path.windows(2).enumerate().skip(after.0) {
        let (a, b) = (w[0], w[1]);
        let from = if si == after.0 { after.1 } else { f64::NEG_INFINITY };
        let (lo, hi) = bounds(&[a, b]);
        let mut best: Option<(f64, usize, Vec2)> = None;
        for (ci, poly, (plo, phi)) in &trimmable {
            if plo.x > hi.x || plo.y > hi.y || phi.x < lo.x || phi.y < lo.y {
                continue;
            }
            for e in poly.windows(2) {
                let Some((t, q)) = seg_cross(a, b, e[0], e[1]) else { continue };
                if t > from + 1e-9 && best.is_none_or(|x| t < x.0) {
                    best = Some((t, *ci, q));
                }
            }
        }
        if let Some((t, ci, q)) = best {
            return Some((si, t, ci, q));
        }
    }
    None
}

/// Whether trim may change curve `ci` (what [`live_curve_arg`] accepts, and not an infinite line).
/// A projected curve counts when it can be cut live (#8979); the hidden source of pieces does not.
fn curve_ok(sk: &Sketch, ci: usize) -> bool {
    let Some(c) = sk.curves.get(ci) else { return false };
    !c.infinite && (!sk.is_linked_curve(ci) || refuse_unlive(sk, ci, "sketch.trim.path").is_ok()) && !sk.is_freeform_offset_output(&c.id)
}

/// Where segment `a`–`b` crosses segment `c`–`d`: the parameter along `a`–`b` and the point.
fn seg_cross(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> Option<(f64, Vec2)> {
    let (r, s) = (b - a, d - c);
    let den = r.cross(s);
    if den.abs() <= 1e-15 * r.len2().max(s.len2()).max(1e-30) {
        return None;
    }
    let t = (c - a).cross(s) / den;
    let u = (c - a).cross(r) / den;
    ((0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)).then(|| (t, a + r * t))
}

/// Preview or trim the pieces crossed by a path, skipping protected or unsupported geometry.
fn trim_path(s: &mut Session, p: &Value) -> Result<Value> {
    reply("sketch.trim.path", trim_path_reply(s, p)?)
}

fn trim_path_reply(s: &mut Session, p: &Value) -> Result<TrimPathResult> {
    let cmd = "sketch.trim.path";
    let path = vec2_list(cmd, p, "points", MAX_PATH_POINTS)?;
    if path.len() < 2 {
        return Err(bad(cmd, "`points` needs at least two positions"));
    }
    if bool_(p, "dry_run").unwrap_or(false) {
        if let Some(out) = trim_path_preview(s, p, &path)? {
            return Ok(out);
        }
        #[cfg(test)]
        trim_path_counts::scratch();
        let mut t = s.scratch();
        let mut q = p.clone();
        if let Some(o) = q.as_object_mut() {
            o.remove("dry_run");
        }
        let mut out = trim_path_reply(&mut t, &q)?;
        out.dry_run = Some(true);
        return Ok(out);
    }
    let model_edit = !s.sheet_sketching();
    let sketch = if model_edit { Some(sketch_store::target(s, p, cmd)?) } else { None };
    let mut followed = Vec::new();
    let on_lines = cut_notes::Watch::of(s, sketch);
    let (mut patterns, mut warnings) = (Vec::new(), Vec::new());
    let live_driven = measured_now(s);
    let ((trimmed, removed, skipped), info) = edit(s, p, cmd, false, |sk, doc| {
        patterns.clone_from(&sk.patterns);
        let whole = on_lines.sketch(sk, doc);
        let watch = connector_watch(sk, doc, sketch);
        let mut cuts = Vec::new();
        let before_ids = curve_ids(sk);
        let trims = trim_along(sk, &mut TrimDoc::Edit(doc, sketch), live_driven.as_ref(), &mut cuts, &path, cmd)?;
        if let Some(sketch) = sketch {
            drop_vanished(sk, &mut cuts);
            for (curve, pieces) in &cuts {
                doc.follow_split_curve(sketch, curve, pieces);
            }
            // A later crossing of the stroke can take away a piece an earlier one made.
            for gone in cuts.iter().flat_map(|(_, pieces)| pieces).filter(|p| !before_ids.contains(*p) && sk.curve_index(p).is_none()) {
                doc.follow_split_curve(sketch, gone, &[]);
            }
            warnings = on_lines.follow(doc, whole.as_ref(), sk, &cuts);
        }
        follow_cut(doc, watch, sk);
        followed = cuts;
        Ok(trims)
    })?;
    if let Some(sketch) = sketch {
        super::sketch_project::follow_split_links(s, sketch, &followed)?;
    }
    if model_edit {
        #[cfg(test)]
        trim_path_counts::prune();
        s.doc_mut().prune_model_params_without_users();
    }
    let released_patterns = released_patterns(s, p, cmd, &patterns)?;
    Ok(TrimPathResult {
        trimmed,
        removed,
        skipped,
        sketch: info,
        released_patterns,
        warnings,
        dry_run: None,
        created: None,
        param_warnings: Vec::new(),
    })
}

/// What a trim along a path did: each trim's result, each removed piece as a polyline, and why
/// crossings were passed over, each reason once.
type PathTrims = (Vec<TrimOutcome>, Vec<Vec<[f64; 2]>>, Vec<String>);

/// Trim each piece of `sk` that `path` crosses, in the order it crosses them; refused when none is.
fn trim_along(
    sk: &mut Sketch,
    doc: &mut TrimDoc<'_>,
    live_driven: Option<&std::collections::BTreeMap<String, solidcraft_doc::expr::Value>>,
    cuts: &mut Vec<(String, Vec<String>)>,
    path: &[Vec2],
    cmd: &str,
) -> Result<PathTrims> {
    let mut trimmed: Vec<TrimOutcome> = Vec::new();
    let mut removed: Vec<Vec<[f64; 2]>> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    let mut after = (0, f64::NEG_INFINITY);
    for _ in 0..MAX_PATH_TRIMS {
        let Some((si, t, ci, q)) = next_crossing(sk, path, after) else { break };
        after = (si, t);
        // A piece trim refuses (a closed spline crossed once) stays as it was, including any
        // downstream profile selections frozen before an attempted topology offset release.
        let before = sk.clone();
        let before_features =
            if sk.offsets.iter().any(|o| o.topology.is_some()) { doc.freeze_target().map(|(d, _)| d.features.clone()) } else { None };
        let id: Vec<String> = sk.curves.get(ci).map(|c| c.id.clone()).into_iter().collect();
        let cut = super::sketch_group::refuse_members(sk, &id, cmd).and_then(|()| release_trim_offsets(sk, doc, live_driven, ci, q, cmd)).and_then(
            |(ci, released)| {
                let ci = detach_linked(sk, ci, cmd)?;
                let follows = sk.curves.get(ci).and_then(|c| c.cut_from.clone());
                let cut = sk.curves.get(ci).map(|c| c.id.clone()).unwrap_or_default();
                let before_ids = curve_ids(sk);
                let (out, gone) = remove_piece(sk, ci, q, cmd)?;
                if let Some(pieces) = cut_pieces(sk, &cut, &before_ids) {
                    cuts.push((cut, pieces));
                }
                Ok((out.released(released).following(follows), gone))
            },
        );
        match cut {
            Ok((out, gone)) => {
                trimmed.push(out);
                removed.push(gone.iter().map(|v| [v.x, v.y]).collect());
            }
            Err(e) => {
                *sk = before;
                if let (Some(saved), Some((target_doc, _))) = (before_features, doc.freeze_target()) {
                    target_doc.features = saved;
                }
                let why = e.to_string().replace(&format!("{cmd}: "), "");
                if !skipped.contains(&why) {
                    skipped.push(why);
                }
            }
        }
    }
    if trimmed.is_empty() {
        return Err(bad(cmd, skipped.first().cloned().unwrap_or_else(|| "the path crosses no curve that can be trimmed".into())));
    }
    Ok((trimmed, removed, skipped))
}

/// A dry run's reply without a scratch session or a copy of the design (#27954): Trim's edit of
/// the sketch alone, solved as that edit would solve it. `None` where only the scratch session's
/// edit gives the reply exactly: on a sheet sketch (its own store), while a motion's poses are
/// previewed (a scratch session doesn't show them to the links it refreshes), or unless the solve
/// plainly reads no parameter the edit's pruning of model parameters could take away first (it
/// solves after that pruning; see [`solve_reads_only`]).
fn trim_path_preview(s: &Session, p: &Value, path: &[Vec2]) -> Result<Option<TrimPathResult>> {
    let cmd = "sketch.trim.path";
    if s.sheet_sketching() || s.pending_poses.is_some() {
        return Ok(None);
    }
    let id = sketch_store::target(s, p, cmd)?;
    let stored = sketch_store::read(&s.doc, id)?;
    // A design sketch's dimensions keep their parameters from that pruning.
    let kept: Vec<String> = stored.dimension_params().into_iter().cloned().collect();
    if s.doc.feature(id).is_none() || !solve_reads_only(stored, &kept) {
        return Ok(None);
    }
    let live_driven = measured_now(s);
    let on_lines = cut_notes::Watch::of(s, Some(id));
    let preview = super::sketch::preview_edit(s, p, cmd, |sk, doc| {
        let whole = on_lines.sketch(sk, doc);
        let mut cuts = Vec::new();
        let trims = trim_along(sk, &mut TrimDoc::Preview(doc), live_driven.as_ref(), &mut cuts, path, cmd)?;
        let notes = on_lines.preview(doc, whole.as_ref(), sk, &cuts);
        Ok(solve_reads_only(sk, &kept).then_some((trims, notes)))
    })?;
    Ok(preview.map(|(((trimmed, removed, skipped), warnings), info)| TrimPathResult {
        trimmed,
        removed,
        skipped,
        sketch: info,
        // A sketch with patterns is left to the scratch session ([`solve_reads_only`]).
        released_patterns: Vec::new(),
        warnings,
        dry_run: Some(true),
        created: None,
        param_warnings: Vec::new(),
    }))
}

/// Whether solving `sk` reads parameters only as the values of dimensions driven by one of
/// `params` (the stored sketch's, which the pruning keeps). The other readers are left to the
/// scratch session rather than matched one by one: points and 3D constraints placed by
/// expressions, equation curves, patterns, and named driven dimensions (their settling evaluates
/// every parameter again; a driven dimension without a name reads none).
fn solve_reads_only(sk: &Sketch, params: &[String]) -> bool {
    sk.points.iter().all(|p| p.exprs.is_none())
        && sk.equations.is_empty()
        && sk.wire_constraints.is_empty()
        && sk.patterns.is_empty()
        && sk.driven_dimensions().is_empty()
        && sk.dimension_params().into_iter().all(|name| params.contains(name))
}

/// Scratch sessions `sketch.trim.path` dry runs took, and prunes of model parameters its edits
/// ran, on this thread (#27954).
#[cfg(test)]
pub(super) mod trim_path_counts {
    use std::cell::Cell;

    thread_local! {
        static COUNTS: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
    }

    pub fn scratch() {
        COUNTS.with(|c| c.set((c.get().0 + 1, c.get().1)));
    }

    pub fn prune() {
        COUNTS.with(|c| c.set((c.get().0, c.get().1 + 1)));
    }

    /// (scratch sessions, prunes) since the last call.
    pub fn take() -> (usize, usize) {
        COUNTS.with(|c| c.replace((0, 0)))
    }
}

/// Cuts closer than this to a curve's end or to each other are one place (mm).
const BREAK_GAP: f64 = 1e-6;

fn break_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.break";
    let points = if p.get("points").is_some() { Some(vec2_list(cmd, p, "points", MAX_BREAK_POINTS)?) } else { None };
    let model_edit = !s.sheet_sketching();
    // A drawn 3D curve splits at the places picked over it (#23110).
    if model_edit
        && let Some(wire) = str_(p, "curve")
        && sketch_store::read(&s.doc, sketch_store::target(s, p, cmd)?)?.wire_index(wire).is_some()
    {
        let at = match points {
            Some(list) => list,
            None => vec![req_vec2(cmd, p, "at")?],
        };
        let (out, info, warnings) = super::sketch_3d::break_drawn(s, p, cmd, wire, &at)?;
        return reply(
            cmd,
            BreakResult {
                curves: out,
                sketch: info,
                released_patterns: Vec::new(),
                warnings,
                created: None,
                follows: None,
                param_warnings: Vec::new(),
            },
        );
    }
    let sketch = if model_edit { Some(sketch_store::target(s, p, cmd)?) } else { None };
    let mut cuts = Vec::new();
    let on_lines = cut_notes::Watch::of(s, sketch);
    let (mut patterns, mut warnings) = (Vec::new(), Vec::new());
    let (out, info) = edit(s, p, cmd, false, |sk, doc| {
        patterns.clone_from(&sk.patterns);
        let whole = on_lines.sketch(sk, doc);
        let ci = live_curve_arg(sk, p, cmd)?;
        let ci = detach_linked(sk, ci, cmd)?;
        let watch = connector_watch(sk, doc, sketch);
        let cut = sk.curves.get(ci).map(|c| c.id.clone()).unwrap_or_default();
        let before_ids = curve_ids(sk);
        if points.is_none()
            && let Some(end) = break_shared_end(sk, ci, req_vec2(cmd, p, "at")?)
        {
            separate_end(sk, ci, end)?;
            return Ok(ids_of(sk, &[ci]));
        }
        let points = match &points {
            Some(list) => {
                let mut rest = Vec::new();
                let mut separated = false;
                for q in list {
                    match break_shared_end(sk, ci, *q) {
                        Some(end) => {
                            separate_end(sk, ci, end)?;
                            separated = true;
                        }
                        None => rest.push(*q),
                    }
                }
                if separated && rest.is_empty() {
                    return Ok(ids_of(sk, &[ci]));
                }
                Some(rest)
            }
            None => None,
        };
        loosen_along(sk, ci);
        if sk.curves.get(ci).is_some_and(|c| c.kind.is_freeform()) {
            let r = if let Some(points) = &points {
                super::sketch_freeform::break_at_points(sk, ci, points, cmd)?
            } else {
                let at = req_vec2(cmd, p, "at")?;
                super::sketch_freeform::trim_or_break(sk, ci, at, false, cmd)?
            };
            if let Some(sketch) = sketch
                && let Some(pieces) = cut_pieces(sk, &cut, &before_ids)
            {
                doc.follow_split_curve(sketch, &cut, &pieces);
                cuts.push((cut, pieces));
            }
            follow_cut(doc, watch, sk);
            return Ok(r["curves"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default());
        }
        // Its new ends would follow the source curves as trim's and extend's would: a broken
        // offset arc came out in three pieces that went the long way round, and the solve
        // moved curves the break never touched.
        refuse_offset_ends(sk, ci, "break", cmd)?;
        let sh = sk.shape(ci).ok_or_else(|| bad(cmd, "curve"))?;
        let (ts, cutters): (Vec<f64>, Vec<Option<Boundary>>) = if let Some(list) = &points {
            // A cut on a point already there (a point held on the curve, or one held at the
            // middle of any line through the cut, as a center rectangle's centre) keeps that
            // point, as the same cut given `at` does (#30180). A plain crossing still gets a free
            // new point. The crossings only serve that reuse: when they cannot be found (a
            // free-form curve the search refuses), the points held on the curve still count and
            // the break goes on.
            let (known, searched) = match trim_cuts(sk, ci, cmd) {
                Ok(cuts) => (cuts.cuts, true),
                Err(_) => {
                    let mut cuts = Vec::new();
                    for (point, position) in boundary_points(sk, ci) {
                        if let Some(parameter) = on_bounded(&sh, position) {
                            Boundary::add_point(&mut cuts, parameter, position, point);
                        }
                    }
                    drop_end_cuts(&sh, &mut cuts);
                    (cuts, false)
                }
            };
            let mut v: Vec<(f64, Option<Boundary>)> = list
                .iter()
                .map(|q| {
                    let t = sh.param(sh.project(*q));
                    let at = sh.point(t);
                    let held = known.iter().find(|c| c.position.dist(at) < TOL * 10.0).and_then(|c| {
                        if c.point.is_some() {
                            return Some(*c);
                        }
                        // The line that holds the point at its middle is the cutter here, whichever
                        // curve the crossing search kept for this place.
                        middle_holder(sk, c.position, ci).map(|l| Boundary { cutter: Some(l), ..*c })
                    });
                    // With no crossings found, a point held at the middle of a line through this
                    // place (a center rectangle's centre) is still found by that line.
                    let held = held.or_else(|| {
                        (!searched).then(|| middle_holder(sk, at, ci)).flatten().map(|l| Boundary {
                            parameter: t,
                            position: at,
                            cutter: Some(l),
                            point: None,
                        })
                    });
                    // Every entry on one held point cuts at that point: one cut, not one each
                    // side of it.
                    (held.map_or(t, |c| c.parameter), held)
                })
                .collect();
            // Entries on a point already there go first, so a free entry a hair from one (within
            // 1e-9 of the parameter, a micrometre on a long line) gives way to it.
            v.sort_by_key(|e| e.1.is_none());
            let mut kept: Vec<(f64, Option<Boundary>)> = Vec::new();
            for e in v {
                if !kept.iter().any(|k| (k.0 - e.0).abs() <= 1e-9) {
                    kept.push(e);
                }
            }
            kept.sort_by(|a, b| a.0.total_cmp(&b.0));
            kept.into_iter().unzip()
        } else {
            let at = req_vec2(cmd, p, "at")?;
            let (cuts, full) = trim_cuts(sk, ci, cmd)?.around(sh.param(sh.project(at)));
            if cuts.is_empty() {
                return Err(no_break_place(cmd, full));
            }
            (cuts.iter().map(|c| c.parameter).collect(), cuts.into_iter().map(Some).collect())
        };
        let (t0, t1) = sh.range();
        if ts.is_empty() || (!sh.is_full() && ts.iter().any(|t| *t <= t0 || *t >= t1)) {
            return Err(bad(cmd, "nothing to break at there"));
        }
        // A cut on (or a hair from) an end or another cut would make a piece of no length, and
        // its ties: where a curve ends, or touches a tangent arc, it is already broken.
        let ends = if sh.is_full() { Vec::new() } else { vec![sh.point(t0), sh.point(t1)] };
        // A cut on a point already there goes first: a free cut a hair from it gives way.
        let mut kept: Vec<(f64, Option<Boundary>)> = Vec::new();
        let (on_points, free): (Vec<_>, Vec<_>) = ts.iter().zip(&cutters).partition(|(_, c)| c.is_some());
        for (t, c) in on_points.into_iter().chain(free) {
            let q = sh.point(*t);
            if !ends.iter().chain(kept.iter().map(|k| sh.point(k.0)).collect::<Vec<_>>().iter()).any(|e| e.dist(q) < BREAK_GAP) {
                kept.push((*t, *c));
            }
        }
        kept.sort_by(|a, b| a.0.total_cmp(&b.0));
        if kept.is_empty() {
            return Err(bad(cmd, "the curve is already broken there"));
        }
        let (ts, cutters): (Vec<f64>, Vec<Option<Boundary>>) = kept.into_iter().unzip();
        // A cut on a point held at the middle of either line joins the pieces at that point.
        let midpoints = held_midpoints(sk, ci);
        let before = (!midpoints.is_empty()).then(|| sk.clone());
        // Its length (and its midpoint, an equal length) measured the whole curve: left on the
        // first piece, it would stretch that piece back to the old size and skew the sketch.
        release_extent(sk, ci);
        let (pieces, pts) = split_at(sk, ci, &ts, cmd)?;
        let mut welded = Vec::new();
        for (pi, c) in pts.iter().zip(&cutters) {
            if let Some(cut) = c
                && let Some(m) = hold_cut(sk, before.as_ref(), &midpoints, *pi, *cut)?
            {
                for piece in &pieces {
                    if let Some(curve) = sk.curves.get_mut(*piece) {
                        curve.kind.map_points(&|p| if p == *pi { m } else { p });
                    }
                }
                welded.push(*pi);
            }
        }
        rebind_attached_points(sk, ci, &pieces);
        sk.remove_points(&welded);
        tie(sk, &pieces)?;
        if matches!(cutters.as_slice(), [Some(cut)] if cut.cutter.is_none() && cut.point.is_some_and(|p| midpoints.contains(&p)))
            && let [a, b] = pieces.as_slice()
        {
            // Both pieces share the held point. Equal lengths keep it halfway along their common line.
            add_c(sk, ConstraintKind::Equal { a: *a, b: *b })?;
        }
        if let Some(sketch) = sketch
            && let Some(pieces) = cut_pieces(sk, &cut, &before_ids)
        {
            doc.follow_split_curve(sketch, &cut, &pieces);
            cuts.push((cut, pieces));
            warnings = on_lines.follow(doc, whole.as_ref(), sk, &cuts);
        }
        follow_cut(doc, watch, sk);
        Ok(ids_of(sk, &pieces))
    })?;
    if let Some(sketch) = sketch {
        super::sketch_project::follow_split_links(s, sketch, &cuts)?;
    }
    if model_edit {
        s.doc_mut().prune_model_params_without_users();
    }
    let follows = out.iter().find_map(|id| source_of(s, p, cmd, id));
    let released_patterns = released_patterns(s, p, cmd, &patterns)?;
    reply(cmd, BreakResult { curves: out, sketch: info, released_patterns, warnings, created: None, follows, param_warnings: Vec::new() })
}

/// The end of curve `ci` at `at` that another curve also ends at or passes through: Break there
/// separates the two (#7410).
pub fn break_shared_end(sk: &Sketch, ci: usize, at: Vec2) -> Option<usize> {
    let (a, b) = sk.curves.get(ci)?.kind.ends()?;
    let end = [a, b].into_iter().find(|&e| sk.point(e).is_some_and(|q| q.dist(at) <= 1e-6))?;
    sk.curves.iter().enumerate().any(|(oi, c)| oi != ci && uses(c, end)).then_some(end)
}

/// Give curve `ci` its own point in place of `end`, at the same place (`<curve>.start` or
/// `.end` when that id is free): the curves that met there stay where they are, no longer joined.
fn separate_end(sk: &mut Sketch, ci: usize, end: usize) -> Result<()> {
    let pos = sk.point(end).ok_or_else(|| bad("sketch.break", "point"))?;
    let curve = sk.curves.get(ci).ok_or_else(|| bad("sketch.break", "curve"))?;
    let role = if curve.kind.ends().is_some_and(|(a, _)| a == end) { "start" } else { "end" };
    let name = format!("{}.{role}", curve.id);
    let own = match sk.add_point(pos, Some(&name)) {
        Ok(i) => i,
        Err(solidcraft_sketch::SketchError::Duplicate(_)) => sk.add_point(pos, None)?,
        Err(e) => return Err(e.into()),
    };
    if let Some(c) = sk.curves.get_mut(ci) {
        c.kind.map_points(&|q| if q == end { own } else { q });
    }
    Ok(())
}

/// How far a line with nothing in its way extends: the reach its preview draws, and the length
/// `sketch.extend` adds, so clicking a preview that overhangs its target adds that line instead
/// of nothing.
const EXTEND_REACH: f64 = 50.0;

/// One end of a line growing along its own support, and what stops it.
///
/// A line extends past either of its ends, running on along its own straight support until the
/// first geometry in the way. `sketch.extend` and its preview both take this aim, so the preview
/// draws the line the click adds, never one the command refuses.
#[derive(Clone, Copy, Debug)]
struct LineAim {
    /// The end that grows.
    end: usize,
    /// The point the extension stops at: the first geometry on the way, or the reach past the end
    /// when nothing is in the way.
    hit: Vec2,
    /// The curve that stops it there, and the stop as the sketch's own point when the sketch
    /// already has one there.
    cutter: Option<usize>,
    stop: Option<usize>,
}

/// The end of line `ci` a growth starts from: the end nearest `toward`, with the checks that it
/// may move. `None` for an infinite line or a curve that is not a line.
struct LineEnd {
    end: usize,
    at_b: bool,
    end_pt: Vec2,
    dir: Vec2,
    length: f64,
    sh: Shape,
}

fn line_end(sk: &Sketch, ci: usize, toward: Vec2) -> Result<Option<LineEnd>> {
    let cmd = "sketch.extend";
    // An infinite line has no end to grow: moving either of its points moves the whole line.
    let Some(curve) = sk.curves.get(ci).filter(|c| !c.infinite) else { return Ok(None) };
    let CurveKind::Line { a: pa, b: pb } = curve.kind else { return Ok(None) };
    let sh = sk.shape(ci).ok_or_else(|| bad(cmd, "curve"))?;
    let (qa, qb) = (sk.point(pa).unwrap_or_default(), sk.point(pb).unwrap_or_default());
    let at_b = toward.dist(qb) <= toward.dist(qa);
    let (end, end_pt) = if at_b { (pb, qb) } else { (pa, qa) };
    let dir = (end_pt - if at_b { qa } else { qb }).normalized().ok_or_else(|| bad(cmd, "cannot determine extension direction"))?;

    // A neighbour running on the same way as the extension has it nowhere to go.
    for (oi, c) in sk.curves.iter().enumerate() {
        if oi == ci || c.spline_guide_owner().is_some() || !uses(c, end) {
            continue;
        }
        // Arcs do not block a line: the line runs past the point they share.
        if let CurveKind::Line { a: na, b: nb } = c.kind {
            let other_idx = if na == end { nb } else { na };
            let v = sk.point(other_idx).unwrap_or_default() - end_pt;
            if v.cross(dir).abs() < 1e-6 && v.dot(dir) > 1e-6 {
                return Err(bad(cmd, "that end is connected to other geometry"));
            }
        }
    }
    Ok(Some(LineEnd { end, at_b, end_pt, dir, length: qa.dist(qb), sh }))
}

/// The first geometry a line meets when it grows past the end of `ci` nearest `at`, or the reach
/// past that end when nothing is in the way. Two curves stopping it equally far are one stop: the
/// first of them is taken.
fn line_aim(sk: &Sketch, ci: usize, at: Vec2) -> Result<Option<LineAim>> {
    let cmd = "sketch.extend";
    let Some(LineEnd { end, at_b, end_pt, dir, length, sh }) = line_end(sk, ci, at)? else { return Ok(None) };

    // Candidate stops on the line's unbounded support beyond the chosen end.
    let mut best: Option<(f64, Vec2, usize)> = None;
    let mut budget = 1_000_000usize;
    let mut segment_count = 0usize;
    let sources = sk.cut_sources();
    for (oi, other) in sk.curves.iter().enumerate() {
        if oi == ci || other.spline_guide_owner().is_some() || sources.get(oi).copied().unwrap_or(false) {
            continue;
        }
        let mut pieces = sk.exact_segs(oi).unwrap_or_else(|| sk.segs(oi));
        // An infinite line (#1359) is a boundary along its whole line.
        if other.infinite {
            pieces = pieces.iter().map(|s| support::endless(s, sh.point(sh.param(at)))).collect();
        }
        segment_count += pieces.len();
        if segment_count > 16_384 {
            return Err(bad(cmd, "too many exact curve pieces to extend safely"));
        }
        for piece in &pieces {
            for q in support::hits(&sh, piece, &mut budget)? {
                let t = sh.param(q);
                let travel = if at_b { (t - 1.0) * length } else { -t * length };
                if travel <= TOL * 10.0 {
                    continue;
                }
                // Equally far stops are both on the way: the first one found is the stop.
                if best.is_none_or(|x| travel < x.0 - TOL) {
                    best = Some((travel, q, oi));
                }
            }
        }
    }

    let (hit, cutter, stop) = match best {
        Some((_, q, oi)) => (q, Some(oi), stop_point(sk, ci, q)),
        None => (end_pt + dir * EXTEND_REACH, None, None),
    };
    Ok(Some(LineAim { end, hit, cutter, stop }))
}

/// Preview the extend operation without modifying the sketch: the point the line past the end
/// nearest `hover_pos` reaches, from the same search `sketch.extend` makes. `None` when the curve
/// is not a line to extend, when it is an infinite line, or when the extension has nowhere to go
/// (the end is connected to a line running on from it).
pub fn extend_preview(sk: &solidcraft_sketch::Sketch, ci: usize, hover_pos: Vec2) -> Option<Vec2> {
    line_aim(sk, ci, hover_pos).ok().flatten().map(|aim| aim.hit)
}

/// Which end of line, arc, conic or open spline `ci` an Extend at `at` grows, as `sketch.extend` and its previews
/// choose it: `Some(true)` for its `b` end. Unless the sketch has an infinite line (which is cut
/// short about the cursor), [`extend_preview`] and [`extend_arc_preview`] depend on `at` only
/// through this choice, so a hover may keep a preview while the cursor stays nearer that end.
pub fn extend_end_at(sk: &Sketch, ci: usize, at: Vec2) -> Option<bool> {
    if let Some(at_b) = super::sketch_extend_freeform::spline_end_at(sk, ci, at).or_else(|| super::sketch_extend_freeform::conic_end_at(sk, ci, at)) {
        return Some(at_b);
    }
    let (CurveKind::Line { a, b } | CurveKind::Arc { a, b, .. }) = sk.curves.get(ci)?.kind else { return None };
    let (qa, qb) = (sk.point(a)?, sk.point(b)?);
    Some(at.dist(qb) <= at.dist(qa))
}

/// One end of an arc growing along the arc's own circle, as a new arc, and what stops it.
///
/// Arcs extend both ways: past their `b` end counter-clockwise and past their `a` end clockwise,
/// each as far as the first geometry on that path. The path ends at the arc's far end, where the
/// arc itself begins again, so an extension never runs over the arc it grows from; reaching it
/// closes the gap between the two ends.
#[derive(Clone, Copy, Debug)]
struct ArcAim {
    /// The arc's end that grows (a point index), and the far end the extension must not pass.
    end: usize,
    far: usize,
    /// Whether the growing end is the arc's `b` end: `b` grows counter-clockwise, `a` clockwise.
    at_b: bool,
    /// The arc's circle: the centre itself and the radius.
    centre: Vec2,
    radius: f64,
    /// The angle the growing end sits at, and how far round the circle the extension travels.
    end_angle: f64,
    travel: f64,
    /// The point the extension stops at, and the curve that stops it there (none when the stop is
    /// a meeting point the caller chose).
    hit: Vec2,
    cutter: Option<usize>,
}

impl ArcAim {
    /// The extension as points along the circle, the growing end first.
    fn points(&self) -> Vec<Vec2> {
        const N: usize = 64;
        let dir = if self.at_b { 1.0 } else { -1.0 };
        (0..=N).map(|i| self.centre + Vec2::from_angle(self.end_angle + dir * self.travel * i as f64 / N as f64) * self.radius).collect()
    }
}

/// The end of arc `ci` a growth starts from: the end nearest `toward`, the far end the growth must
/// not pass, and the arc's circle. `None` for a whole circle or a curve that is not an arc.
#[derive(Clone, Copy)]
struct ArcEnd {
    end: usize,
    far: usize,
    far_pt: Vec2,
    at_b: bool,
    centre: Vec2,
    r: f64,
    end_angle: f64,
    /// How far round the circle the growth may travel: up to the far end, where the arc begins.
    reach: f64,
    angle_tol: f64,
    far_tol: f64,
}

fn arc_end(sk: &Sketch, ci: usize, toward: Vec2, cmd: &str) -> Result<Option<ArcEnd>> {
    let Some(CurveKind::Arc { a, b, .. }) = sk.curves.get(ci).map(|c| c.kind.clone()) else { return Ok(None) };
    let Some(Shape::Round { c: centre, r, start, sweep }) = sk.shape(ci) else { return Ok(None) };
    if !(r.is_finite() && r > 0.0) || !start.is_finite() || !sweep.is_finite() {
        return Err(bad(cmd, "the arc's circle is not usable"));
    }
    // A whole circle has no end to grow from.
    if sweep >= TAU - 1e-12 {
        return Ok(None);
    }
    let (Some(qa), Some(qb)) = (sk.point(a), sk.point(b)) else { return Ok(None) };
    let at_b = toward.dist(qb) <= toward.dist(qa);
    let (end, far, far_pt, end_angle) = if at_b { (b, a, qa, start + sweep) } else { (a, b, qb, start) };
    Ok(Some(ArcEnd { end, far, far_pt, at_b, centre, r, end_angle, reach: TAU - sweep, angle_tol: TOL / r, far_tol: TOL * 10.0 / r }))
}

/// The first geometry an arc meets when it grows from the end of `ci` nearest `at`. Both ends
/// grow: past `b` counter-clockwise, past `a` clockwise, and only as far as the nearest curve on
/// that path stops them. With nothing in the way the extension runs on to the arc's own far end,
/// closing the arc into a full circle. Two curves stopping it equally far are one stop: the first
/// is taken.
fn arc_aim(sk: &Sketch, ci: usize, at: Vec2, cmd: &str) -> Result<Option<ArcAim>> {
    let Some(ae) = arc_end(sk, ci, at, cmd)? else { return Ok(None) };
    // The extension runs from the growing end round to the far end, where the arc itself begins
    // again: it may stop on it (closing the gap between the two ends) but not pass it.
    let ArcEnd { end, far, far_pt, at_b, centre, r, end_angle, reach, angle_tol, far_tol } = ae;
    let circle = Shape::Round { c: centre, r, start: 0.0, sweep: TAU };
    let mut best: Option<(f64, Vec2, usize)> = None;
    let mut budget = 1_000_000usize;
    let mut segment_count = 0usize;
    let sources = sk.cut_sources();
    for (oi, curve) in sk.curves.iter().enumerate() {
        if oi == ci || curve.spline_guide_owner().is_some() || sources.get(oi).copied().unwrap_or(false) {
            continue;
        }
        // A circle passes over arcs lying on it, so no intersection reports them: an arc on the
        // same circle stops the extension where it begins along the way, and the gap ends there.
        if matches!(curve.kind, CurveKind::Arc { .. })
            && let Some(Shape::Round { c: oc, r: or, start: os, sweep: ow }) = sk.shape(oi)
            && oc.dist(centre) <= TOL * 10.0
            && (or - r).abs() <= TOL * 10.0
        {
            if !(os.is_finite() && ow.is_finite() && ow > 0.0) {
                return Err(bad(cmd, "another arc on the same circle is not usable"));
            }
            let (entry, travel) = if at_b { (os, (os - end_angle).rem_euclid(TAU)) } else { (os + ow, (end_angle - os - ow).rem_euclid(TAU)) };
            // Lying on that arc already, or on the point it goes on from, leaves no gap to fill:
            // the extension could only double the arc that is there.
            let into = if at_b { (end_angle - os).rem_euclid(TAU) } else { (os + ow - end_angle).rem_euclid(TAU) };
            if travel <= angle_tol || into <= angle_tol || into < ow - angle_tol {
                return Err(bad(cmd, "the arc already continues into another arc on its circle"));
            }
            if travel > reach + far_tol {
                continue;
            }
            let entry = centre + Vec2::from_angle(entry) * r;
            keep_stop(&mut best, travel, entry, oi, angle_tol);
            continue;
        }
        let mut pieces = sk.exact_segs(oi).unwrap_or_else(|| sk.segs(oi));
        // An infinite line (#1359) is a boundary along its whole line.
        if curve.infinite {
            pieces = pieces.iter().map(|s| support::endless(s, centre)).collect();
        }
        segment_count += pieces.len();
        if segment_count > 16_384 {
            return Err(bad(cmd, "too many exact curve pieces to extend safely"));
        }
        for piece in &pieces {
            for q in support::hits(&circle, piece, &mut budget)? {
                let travel = if at_b { (q - centre).angle() - end_angle } else { end_angle - (q - centre).angle() }.rem_euclid(TAU);
                // The growing end itself (within the intersection's tolerance: a line ending there
                // that touches the circle is found a hair beyond it), or past the arc's far end
                // (where the extension would run over the arc).
                if travel <= far_tol || travel > reach + far_tol {
                    continue;
                }
                keep_stop(&mut best, travel, q, oi, angle_tol);
            }
        }
    }
    // Nothing stops the arc on its way round: it grows all the way to its own far end, closing
    // the gap between its ends into a full circle.
    let (travel, hit, cutter) = match best {
        Some((travel, q, oi)) => (travel, q, Some(oi)),
        None => (reach, far_pt, Some(ci)),
    };
    Ok(Some(ArcAim { end, far, at_b, centre, radius: r, end_angle, travel, hit, cutter }))
}

/// Keep the stop the nearest of the candidates. Two curves stopping the extension equally far are
/// both on the way, so the first one found is taken instead of refusing to choose.
fn keep_stop(best: &mut Option<(f64, Vec2, usize)>, travel: f64, q: Vec2, oi: usize, angle_tol: f64) {
    if best.is_none_or(|x| travel < x.0 - angle_tol) {
        *best = Some((travel, q, oi));
    }
}

/// The point the extension ends at when the sketch already has one there: the arc's own far end
/// (closing the gap between its two ends), or the end of another curve the extension runs into —
/// an arc on the same circle across the gap, or any other curve crossing its path. Joining that
/// point keeps the geometry one chain instead of laying a second point over a point that is
/// there, so a circle met exactly where another curve already ends closes onto that curve.
/// `None` when the stop needs a new point.
fn arc_stop(sk: &Sketch, ci: usize, aim: &ArcAim) -> Option<usize> {
    let at_hit = |p: usize| sk.point(p).is_some_and(|pt| pt.dist(aim.hit) <= TOL * 10.0);
    if at_hit(aim.far) {
        return Some(aim.far);
    }
    sk.curves.iter().enumerate().filter(|(i, _)| *i != ci).find_map(|(_, c)| {
        let (a, b) = c.kind.ends()?;
        [a, b].into_iter().find(|p| at_hit(*p))
    })
}

/// Add the arc an extension needs: a new arc on the same circle as `ci`, from the growing end to
/// the stop, sweeping the way the extension went. The arc being extended keeps its geometry and
/// its constraints; the extension is new geometry.
fn add_arc_extension(sk: &mut Sketch, ci: usize, aim: &ArcAim, stop: Option<usize>) -> Result<String> {
    let centre = match sk.curves.get(ci).map(|c| c.kind.clone()) {
        Some(CurveKind::Arc { c, .. }) => c,
        _ => return Err(bad("sketch.extend", "only arcs extend along their circle")),
    };
    let stop = match stop {
        Some(p) => p,
        None => sk.add_point(aim.hit, None)?,
    };
    // `CurveKind::Arc` always sweeps counter-clockwise from `a` to `b`: growing `b` runs from the
    // arc's end to the stop, growing `a` runs the other way round, from the stop back to the end.
    let kind = if aim.at_b { CurveKind::Arc { c: centre, a: aim.end, b: stop } } else { CurveKind::Arc { c: centre, a: stop, b: aim.end } };
    sk.add_curve(kind, None)?;
    Ok(sk.points.get(stop).map(|x| x.id.clone()).unwrap_or_default())
}

/// The point the extension stops at when the sketch already has one there: an end of another
/// curve at the hit, or a point held at another line's middle there (a center rectangle's
/// centre). Joining that point keeps the extension attached to the geometry that is there
/// instead of laying a second point over it. `None` when the stop needs a new point.
pub(super) fn stop_point(sk: &Sketch, ci: usize, q: Vec2) -> Option<usize> {
    sk.curves
        .iter()
        .enumerate()
        .filter(|(i, c)| *i != ci && c.spline_guide_owner().is_none())
        .find_map(|(_, c)| {
            let (a, b) = c.kind.ends()?;
            [a, b].into_iter().find(|p| sk.point(*p).is_some_and(|pt| pt.dist(q) <= TOL * 10.0))
        })
        .or_else(|| held_middle(sk, q, |l| l != ci))
}

/// Add the line an extension needs, from the growing end to the stop: the sketch's own point
/// when the stop already is one, a new point otherwise. A new point stopped in the middle of a
/// curve is pinned onto it, as the free-end path pins its end, so the extension is attached to
/// the curve it stops on instead of lying loose over it.
fn add_line_extension(sk: &mut Sketch, ci: usize, end: usize, q: Vec2, stop: Option<usize>, cutter: Option<usize>) -> Result<String> {
    let b = match stop {
        Some(p) => p,
        None => {
            let p = sk.add_point(q, None)?;
            if let Some(cutter) = cutter {
                pin(sk, p, cutter)?;
            }
            p
        }
    };
    let new = sk.add_curve(CurveKind::Line { a: end, b }, None)?;
    // The new line is the rest of line `ci`, so it stays in line with it through later edits.
    add_c(sk, ConstraintKind::Collinear { a: ci, b: new })?;
    Ok(sk.points.get(b).map(|x| x.id.clone()).unwrap_or_default())
}

/// Whether the growing end of an arc already carries geometry: another curve starts there, or a
/// constraint holds the point. Such an end keeps its place, so the extension has to be new
/// geometry.
fn arc_end_held(sk: &Sketch, ci: usize, end: usize) -> bool {
    if sk.curves.iter().enumerate().any(|(i, c)| i != ci && uses(c, end)) {
        return true;
    }
    sk.constraints.iter().any(|c| {
        use solidcraft_sketch::ConstraintKind::*;
        match c.kind {
            Coincident { p, q } => p == end || q == end,
            Fix { p } | PointOnCurve { p, .. } | PointAlong { p, .. } | Midpoint { p, .. } => p == end,
            HorizontalPoints { p, q } | VerticalPoints { p, q } | Symmetric { p, q, .. } => p == end || q == end,
            _ => false,
        }
    })
}

/// Extend an arc, in either direction, up to the first geometry on the way. A free end grows in
/// place, so the sketch keeps one arc; an end that already carries geometry, or a stop where the
/// sketch already has a point, is joined by a new arc instead.
fn extend_arc(sk: &mut Sketch, ci: usize, at: Vec2) -> Result<String> {
    let cmd = "sketch.extend";
    let Some(aim) = arc_aim(sk, ci, at, cmd)? else {
        return Err(bad(cmd, "an arc that is already a whole circle has no end to extend"));
    };
    grow_arc(sk, ci, aim)
}

/// Grow arc `ci` from the end `aim` names, to `aim.hit`, as [`extend_arc`] does for a click.
fn grow_arc(sk: &mut Sketch, ci: usize, aim: ArcAim) -> Result<String> {
    let stop = arc_stop(sk, ci, &aim);
    // The arc's own far end is where the arc begins again: moving the end onto it would leave a
    // whole circle, so the gap is filled by a new arc joining that end.
    if stop.is_some_and(|p| p == aim.far) || arc_end_held(sk, ci, aim.end) {
        return add_arc_extension(sk, ci, &aim, stop);
    }
    // A free end moves along instead, if the solver lets it. It is tried on a copy: what the
    // driven dimensions read in a place that is not kept goes with it.
    let mut attempt = sk.clone();
    if let Some(pt) = attempt.points.get_mut(aim.end) {
        pt.pos = aim.hit;
    }
    let hold = solidcraft_sketch::Hold { points: (0..sk.points.len()).filter(|i| *i != aim.end).collect(), radii: (0..sk.curves.len()).collect() };
    let moved = solidcraft_sketch::solve_with(&mut attempt, &hold, None, solidcraft_sketch::Analysis::StatusOnly, None).ok()
        && attempt.point(aim.end).is_some_and(|point| point.dist(aim.hit) <= TOL)
        && attempt.points.iter().zip(&sk.points).enumerate().all(|(i, (point, was))| i == aim.end || point.pos.dist(was.pos) <= TOL);
    if !moved {
        // The solve could not put the end where it belongs: the extension is a new arc instead.
        return add_arc_extension(sk, ci, &aim, stop);
    }
    *sk = attempt;
    // Held to the point that is already there or to what else stopped it, the end stays on the
    // geometry it reached.
    if let Some(stop) = stop {
        if stop != aim.end {
            add_c(sk, ConstraintKind::Coincident { p: aim.end, q: stop })?;
        }
    } else if let Some(cutter) = aim.cutter {
        pin(sk, aim.end, cutter)?;
    }
    Ok(sk.points.get(aim.end).map(|x| x.id.clone()).unwrap_or_default())
}

/// The arc `sketch.extend` would add from the end of `ci` nearest `hover_pos`, for the viewport to
/// show before the click: the new arc as points, the growing end first. `None` when the arc cannot
/// grow (it is already a whole circle).
pub fn extend_arc_preview(sk: &solidcraft_sketch::Sketch, ci: usize, hover_pos: Vec2) -> Option<Vec<Vec2>> {
    let aim = arc_aim(sk, ci, hover_pos, "sketch.extend").ok().flatten()?;
    Some(aim.points())
}

fn extend(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.extend";
    let on_sheet = s.sheet_sketching();
    let pair = pair_request(p, cmd)?;
    let pick = if pair.is_none() { Some(req_pick_point(cmd, p, "at")?) } else { None };
    // Drawn 3D lines and arcs extend in 3D (#25678).
    if !on_sheet {
        if let Some((ids, picks)) = &pair {
            let sk = sketch_store::read(&s.doc, sketch_store::target(s, p, cmd)?)?;
            let a_wire = ids.first().is_some_and(|id| sk.wire_index(id).is_some());
            let b_wire = ids.get(1).is_some_and(|id| sk.wire_index(id).is_some());
            if a_wire && b_wire {
                if let (Some(id_a), Some(id_b)) = (ids.first(), ids.get(1)) {
                    let (out, info) = super::sketch_3d::extend_drawn_pair(s, p, cmd, id_a, id_b, *picks)?;
                    return reply(
                        cmd,
                        ExtendResult { moved: out, sketch: info, offset_released: Vec::new(), follows: None, param_warnings: Vec::new() },
                    );
                }
            } else if a_wire || b_wire {
                return Err(bad(cmd, "extend two curves together when both are 2D or both are 3D"));
            }
        } else if let (Some(wire), Some(pick)) = (str_(p, "curve"), pick)
            && sketch_store::read(&s.doc, sketch_store::target(s, p, cmd)?)?.wire_index(wire).is_some()
        {
            let (out, info) = super::sketch_3d::extend_drawn(s, p, cmd, wire, pick)?;
            return reply(cmd, ExtendResult { moved: out, sketch: info, offset_released: Vec::new(), follows: None, param_warnings: Vec::new() });
        }
    }
    let pair_2d = match pair {
        None => None,
        Some((ids, None)) => Some((ids, None)),
        Some((ids, Some([pa, pb]))) => Some((ids, Some([pick_to_plane(s, p, cmd, pa)?, pick_to_plane(s, p, cmd, pb)?]))),
    };
    let at = match pick {
        Some(pk) => pick_to_plane(s, p, cmd, pk)?,
        None => Vec2::default(),
    };
    let sketch = if on_sheet { None } else { Some(sketch_store::target(s, p, cmd)?) };
    let live_driven = measured_now(s);
    let ((out, offset_released), info) = edit(s, p, cmd, true, |sk, doc| {
        // The sheet receiver has already solved the exact paper-owned sketch.
        // Model-only parameter evaluation would discard sheet expressions.
        if !on_sheet {
            let rep = solve_current(sk, doc, live_driven.as_ref())?;
            if !rep.keeps_orientation() {
                return Err(bad(cmd, unsolved(&rep, "solve the existing sketch constraints before extending")));
            }
        }
        if let Some((ids, ats)) = &pair_2d {
            let released = release_extended_copies(sk, doc, live_driven.as_ref(), sketch, ids, cmd)?;
            return Ok((extend_pair(sk, ids, *ats, cmd)?, released));
        }
        // Before the curve is looked up: what is left of a rounded outline is refused as long as its
        // offset holds it, and the release solves the sketch.
        let released = match str_(p, "curve") {
            Some(id) => release_extended_copies(sk, doc, live_driven.as_ref(), sketch, &[id.to_string()], cmd)?,
            None => Vec::new(),
        };
        let ci = live_curve_arg(sk, p, cmd)?;
        let ci = detach_linked(sk, ci, cmd)?;
        refuse_offset_ends(sk, ci, "extend", cmd)?;
        // An infinite line already reaches across the view: moving one of its two points would
        // move the whole line instead of extending it.
        if sk.curves.get(ci).is_some_and(|c| c.infinite) {
            return Err(bad(cmd, "an infinite line has no end to extend: make it a normal line first"));
        }
        // An arc grows along its own circle, either way round: in place when its end is free, as
        // a new arc when the end already carries geometry.
        if matches!(sk.curves.get(ci).map(|c| &c.kind), Some(CurveKind::Arc { .. })) {
            return Ok((extend_arc(sk, ci, at)?, released));
        }
        // The line grows past one end, out to the first geometry on the way, or the reach the
        // preview draws when nothing is in the way. A stop where the sketch already has a point
        // (another curve's end) joins that point instead of doubling it.
        // An open spline grows along its own end span ([`super::sketch_extend_freeform`]).
        if matches!(sk.curves.get(ci).map(|c| &c.kind), Some(CurveKind::Spline { periodic: false, .. })) {
            return Ok((super::sketch_extend_freeform::extend_spline(sk, ci, at, cmd)?, released));
        }
        // A conic grows along the conic itself ([`super::sketch_extend_freeform::extend_conic`]).
        if matches!(sk.curves.get(ci).map(|c| &c.kind), Some(CurveKind::Conic { .. })) {
            return Ok((super::sketch_extend_freeform::extend_conic(sk, ci, at, cmd)?, released));
        }
        let Some(aim) = line_aim(sk, ci, at)? else {
            return Err(bad(cmd, "only lines, arcs, conics and open splines can be extended"));
        };
        Ok((grow_line(sk, ci, aim)?, released))
    })?;
    let follows = str_(p, "curve").and_then(|id| source_of(s, p, cmd, id).or_else(|| sketch_cut_source(s, p, cmd, id)));
    reply(cmd, ExtendResult { moved: out, sketch: info, offset_released, follows, param_warnings: Vec::new() })
}

/// The projected curve that curve `id` was cut from, after an edit (#8979).
fn source_of(s: &Session, p: &Value, cmd: &str, id: &str) -> Option<String> {
    let sk = sketch_store::read(&s.doc, sketch_store::target(s, p, cmd).ok()?).ok()?;
    sk.curves.get(sk.curve_index(id)?)?.cut_from.clone()
}

/// `id` itself when it is the hidden source of cut pieces, after an edit.
fn sketch_cut_source(s: &Session, p: &Value, cmd: &str, id: &str) -> Option<String> {
    let sk = sketch_store::read(&s.doc, sketch_store::target(s, p, cmd).ok()?).ok()?;
    sk.cut_source_of(sk.curve_index(id)?).then(|| id.to_string())
}

/// Grow line `ci` past the end `aim` names, to `aim.hit`. The line itself lengthens when the
/// solver can put that end there, including when another curve shares the end or the end is
/// coincident with another curve's point (#25534). A point that has to stay is left behind and
/// the line takes a new end. A new line is added only when the end cannot move and nothing on
/// the line itself explains why.
fn grow_line(sk: &mut Sketch, ci: usize, aim: LineAim) -> Result<String> {
    let end = aim.end;
    let (q, cutter, stop) = (aim.hit, aim.cutter, aim.stop);
    let neighbors = sk.curves.iter().enumerate().any(|(i, c)| i != ci && c.spline_guide_owner().is_none() && uses(c, end));

    // An end that is only held on curves (a coincident to an edge) lets go of them, so the line
    // itself runs on (#25266). When the solve can't put it there, nothing is released.
    let on_curve = |c: &solidcraft_sketch::Constraint| matches!(c.kind, solidcraft_sketch::ConstraintKind::PointOnCurve { p, .. } if p == end);
    if sk.constraints.iter().any(on_curve) && !sk.constraints.iter().any(|c| !on_curve(c) && holds(&c.kind, end)) {
        let mut released = sk.clone();
        released.constraints.retain(|c| !on_curve(c));
        if let Some(moved) = move_end(&mut released, end, q, stop, cutter)? {
            *sk = released;
            return Ok(moved);
        }
    }

    // An end that is fixed, or held on a point no curve uses, leaves that point where it is and
    // the line takes a new end (#25266). Another curve that shares the point keeps it.
    if held_by_a_point(sk, end)
        && let Some(moved) = detach_line_end(sk, ci, end, q, stop, cutter)?
    {
        return Ok(moved);
    }

    // A corner shared with another curve, or coincident with a point that curve uses, moves
    // when that point can come along (#25534). When it cannot, the line still takes a new end
    // and the old point stays. A dimension on the line itself is named instead of a second line.
    if neighbors || coincident_with_a_used_point(sk, end) {
        if let Some(moved) = move_cluster(sk, end, q, stop, cutter)? {
            return Ok(moved);
        }
        if let Some(moved) = detach_line_end(sk, ci, end, q, stop, cutter)? {
            return Ok(moved);
        }
        if let Some(why) = constraint_on_the_line(sk, ci) {
            return Err(bad("sketch.extend", format!("{why} holds this end, so the line cannot extend")));
        }
        return add_line_extension(sk, ci, end, q, stop, cutter);
    }

    // An end held by a constraint, or lying on a circle or arc, stays where it is too: the
    // extension is a new line from it.
    let end_is_held = sk.constraints.iter().any(|c| holds(&c.kind, end)) || {
        // Geometric check: does the endpoint lie on any circle or arc?
        let ep = sk.point(end).unwrap_or_default();
        sk.curves.iter().any(|curve| match curve.kind {
            // On the circle means its distance to the centre equals the radius: a point merely
            // *inside* the circle is not held by it.
            CurveKind::Circle { c, r } => ((ep - sk.point(c).unwrap_or_default()).len() - r).abs() < TOL,
            // This is an arc's own start or end: it sits on that arc.
            CurveKind::Arc { a, b, .. } => ep.dist(sk.point(a).unwrap_or_default()) < 1e-6 || ep.dist(sk.point(b).unwrap_or_default()) < 1e-6,
            _ => false,
        })
    };

    if end_is_held {
        return add_line_extension(sk, ci, end, q, stop, cutter);
    }

    // A free end moves along instead, if the solver lets it; else a new line.
    match move_end(sk, end, q, stop, cutter)? {
        Some(moved) => Ok(moved),
        None => add_line_extension(sk, ci, end, q, stop, cutter),
    }
}

/// Give line `ci` a new end at `q` and leave `end` where it is, with whatever holds it and
/// whichever other curves use it. A distance that places the whole line stays with the line
/// ([`keep_line_distances`]). `None` when the line itself cannot reach `q`.
fn detach_line_end(sk: &mut Sketch, ci: usize, end: usize, q: Vec2, stop: Option<usize>, cutter: Option<usize>) -> Result<Option<String>> {
    let mut detached = sk.clone();
    keep_line_distances(&mut detached, ci, end);
    let new = detached.add_point(q, None)?;
    if let Some(line) = detached.curves.get_mut(ci) {
        line.kind.map_points(&|p| if p == end { new } else { p });
    }
    // An id naming this line's own end goes on naming it: the point left behind takes the new one.
    let named_for_line = detached
        .points
        .get(end)
        .zip(detached.curves.get(ci))
        .is_some_and(|(p, line)| p.id.strip_prefix(line.id.as_str()).is_some_and(|role| role == ".start" || role == ".end"));
    if named_for_line {
        let ids = detached.points.get(end).zip(detached.points.get(new)).map(|(a, b)| (a.id.clone(), b.id.clone()));
        if let Some((own, fresh)) = ids {
            if let Some(p) = detached.points.get_mut(end) {
                p.id = fresh;
            }
            if let Some(p) = detached.points.get_mut(new) {
                p.id = own;
            }
        }
    }
    if let Some(moved) = move_end(&mut detached, new, q, stop, cutter)? {
        *sk = detached;
        return Ok(Some(moved));
    }
    Ok(None)
}

/// Whether `k` is a distance from end `e` of line `l` to a line held parallel to `l`. It places the
/// whole line, not the end: sliding the end along its line keeps it. A released offset line carries
/// its offset distance this way (#8903).
fn places_line_by_end(sk: &Sketch, l: usize, e: usize, k: &ConstraintKind) -> bool {
    match *k {
        ConstraintKind::PointLineDistance { p, l: from, .. } if p == e && from != l => {
            sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Parallel { a, b } if (a == l && b == from) || (a == from && b == l)))
        }
        _ => false,
    }
}

/// Before end `e` of line `l` is moved or left behind: the distances that place the whole line
/// ([`places_line_by_end`]) are measured from its other end instead, which stays.
fn keep_line_distances(sk: &mut Sketch, l: usize, e: usize) {
    let Some(CurveKind::Line { a, b }) = sk.curves.get(l).map(|c| &c.kind) else { return };
    let stays = if *a == e { *b } else { *a };
    let moved: Vec<usize> = sk.constraints.iter().enumerate().filter(|(_, k)| places_line_by_end(sk, l, e, &k.kind)).map(|(i, _)| i).collect();
    for i in moved {
        if let Some(ConstraintKind::PointLineDistance { p, .. }) = sk.constraints.get_mut(i).map(|k| &mut k.kind) {
            *p = stays;
        }
    }
}

/// Whether `end` is coincident with a point that some curve uses. That point can move with the
/// end when its own constraints allow it.
fn coincident_with_a_used_point(sk: &Sketch, end: usize) -> bool {
    let roots = coincident_points(sk);
    let Some(mine) = roots.get(end).copied() else { return false };
    roots.iter().enumerate().any(|(i, root)| *root == mine && i != end && sk.curves.iter().any(|c| uses(c, i)))
}

/// Move `end` and every point coincident with it to `q`. Other points stay. `None` when the
/// solver cannot put the end there.
fn move_cluster(sk: &mut Sketch, end: usize, q: Vec2, stop: Option<usize>, cutter: Option<usize>) -> Result<Option<String>> {
    let roots = coincident_points(sk);
    let mine = roots.get(end).copied().unwrap_or(end);
    let cluster: Vec<usize> = roots.iter().enumerate().filter(|(_, root)| **root == mine).map(|(i, _)| i).collect();
    // A fixed, linked or pierced point in the cluster has to stay. Moving the whole cluster
    // would carry it along, because a locked point is a constant at wherever it sits when the
    // solve starts. Leave every point, and the caller gives the line a new end (#25534).
    let locked = sk.locked_points();
    if cluster.iter().any(|i| locked.get(*i).copied().unwrap_or(false)) {
        return Ok(None);
    }
    let mut attempt = sk.clone();
    for i in &cluster {
        if let Some(pt) = attempt.points.get_mut(*i) {
            pt.pos = q;
        }
    }
    if let Some(stop) = stop {
        if !cluster.contains(&stop) {
            add_c(&mut attempt, ConstraintKind::Coincident { p: end, q: stop })?;
        }
    } else if let Some(cutter) = cutter {
        pin(&mut attempt, end, cutter)?;
    }
    let before = sk.points.iter().map(|p| p.pos).collect::<Vec<_>>();
    let hold = solidcraft_sketch::Hold {
        points: (0..attempt.points.len()).filter(|i| !cluster.contains(i)).collect(),
        radii: (0..attempt.curves.len()).collect(),
    };
    let moved = solidcraft_sketch::solve_with(&mut attempt, &hold, None, solidcraft_sketch::Analysis::StatusOnly, None).ok()
        && attempt.point(end).is_some_and(|point| point.dist(q) <= TOL)
        && attempt.points.iter().enumerate().all(|(i, point)| cluster.contains(&i) || before.get(i).is_some_and(|was| point.pos.dist(*was) <= TOL));
    if moved {
        *sk = attempt;
        return Ok(Some(sk.points.get(end).map(|x| x.id.clone()).unwrap_or_default()));
    }
    Ok(None)
}

/// A constraint on line `ci` that stops the line itself from lengthening, in words a person
/// can read. A constraint that only holds the old point is left out: the line can leave that
/// point behind.
fn constraint_on_the_line(sk: &Sketch, ci: usize) -> Option<&'static str> {
    for c in &sk.constraints {
        let phrase = match c.kind {
            ConstraintKind::Length { l, .. } if l == ci => Some("a length dimension"),
            ConstraintKind::Equal { a, b } | ConstraintKind::EqualLineArc { a, b } if a == ci || b == ci => Some("an Equal constraint"),
            ConstraintKind::Midpoint { l, .. } if l == ci => Some("a Midpoint constraint"),
            ConstraintKind::LineAngle { l, .. } if l == ci => Some("an angle dimension"),
            _ => None,
        };
        if let Some(phrase) = phrase {
            return Some(phrase);
        }
    }
    None
}

/// Whether point `end` stays put for its own sake: it is fixed, or coincident with points no
/// curve uses, and no other constraint (a dimension of the line, say) speaks of it.
fn held_by_a_point(sk: &Sketch, end: usize) -> bool {
    use solidcraft_sketch::ConstraintKind::*;
    let bare = |p: usize| !sk.curves.iter().any(|c| uses(c, p));
    let mut held = sk.points.get(end).is_some_and(|p| p.fixed);
    for constraint in &sk.constraints {
        match constraint.kind {
            Fix { p } if p == end => held = true,
            Coincident { p, q } if (p == end && bare(q)) || (q == end && bare(p)) => held = true,
            PointOnCurve { p, .. } if p == end => {}
            ref kind if kind.refers_to_point(end) => return false,
            _ => {}
        }
    }
    held
}

/// Whether constraint `kind` holds point `end` where Extend would have to move it.
fn holds(kind: &ConstraintKind, end: usize) -> bool {
    use solidcraft_sketch::ConstraintKind::*;
    match *kind {
        Coincident { p, q } | HorizontalPoints { p, q } | VerticalPoints { p, q } => p == end || q == end,
        Fix { p } | PointOnCurve { p, .. } | PointAlong { p, .. } | Midpoint { p, .. } => p == end,
        Symmetric { p, q, .. } => p == end || q == end,
        _ => false,
    }
}

/// Move point `end` to `q`, held to what stopped it. The attempt is made on a copy, so an end the
/// solver cannot put there leaves the sketch as it was and gives `None`.
fn move_end(sk: &mut Sketch, end: usize, q: Vec2, stop: Option<usize>, cutter: Option<usize>) -> Result<Option<String>> {
    let mut attempt = sk.clone();
    if let Some(pt) = attempt.points.get_mut(end) {
        pt.pos = q;
    }
    // Held to the point that is already there or to what else stopped it, an end stays where
    // the extension put it; an end with nothing to hold it is simply placed there.
    if let Some(stop) = stop {
        if stop != end {
            add_c(&mut attempt, ConstraintKind::Coincident { p: end, q: stop })?;
        }
    } else if let Some(cutter) = cutter {
        pin(&mut attempt, end, cutter)?;
    }
    let before = sk.points.iter().map(|p| p.pos).collect::<Vec<_>>();
    let hold =
        solidcraft_sketch::Hold { points: (0..attempt.points.len()).filter(|i| *i != end).collect(), radii: (0..attempt.curves.len()).collect() };
    let moved = solidcraft_sketch::solve_with(&mut attempt, &hold, None, solidcraft_sketch::Analysis::StatusOnly, None).ok()
        && attempt.point(end).is_some_and(|point| point.dist(q) <= TOL)
        && attempt.points.iter().enumerate().all(|(i, point)| i == end || point.pos.dist(before[i]) <= TOL);
    if moved {
        *sk = attempt;
        return Ok(Some(sk.points.get(end).map(|x| x.id.clone()).unwrap_or_default()));
    }
    Ok(None)
}

/// The two-curve form of `sketch.extend`: `curves` names exactly two curves, `at` optionally one
/// point per curve. `None` when the request is the single-curve form.
fn pair_request(p: &Value, cmd: &str) -> Result<Option<(Vec<String>, Option<[solidcraft_sketch::WirePick; 2]>)>> {
    let Some(list) = p.get("curves") else { return Ok(None) };
    if p.get("curve").is_some() {
        return Err(bad(cmd, "give `curve` with `at` (one curve) or `curves` (two curves), not both"));
    }
    let ids =
        list.as_array().filter(|a| a.len() == 2).and_then(|a| a.iter().map(|v| v.as_str().map(str::to_string)).collect::<Option<Vec<String>>>());
    let Some(ids) = ids else {
        return Err(bad(cmd, "`curves` must be a list of exactly two curve ids"));
    };
    let ats = match p.get("at") {
        None => None,
        Some(v) => {
            let pts = v.as_array().filter(|a| a.len() == 2).and_then(|a| a.iter().map(pick_point).collect::<Option<Vec<_>>>());
            match pts.map(<[solidcraft_sketch::WirePick; 2]>::try_from) {
                Some(Ok(two)) => Some(two),
                _ => return Err(bad(cmd, "with `curves`, `at` is one point per curve: [[x,y],[x,y]]")),
            }
        }
    };
    Ok(Some((ids, ats)))
}

/// How a line or arc of a two-curve extension reaches the meeting point `q`: the growth to apply
/// and its length. `None` when `q` lies behind the chosen end (the extension would shorten the
/// curve), or when the curve cannot grow at all.
fn reach_to(sk: &Sketch, ci: usize, toward: Vec2, q: Vec2, cmd: &str) -> Result<Option<(Grow, f64)>> {
    match sk.curves.get(ci).map(|c| &c.kind) {
        Some(CurveKind::Line { .. }) => {
            let Some(le) = line_end(sk, ci, toward)? else { return Ok(None) };
            let t = le.sh.param(q);
            let travel = if le.at_b { (t - 1.0) * le.length } else { -t * le.length };
            if travel < -TOL * 10.0 {
                return Ok(None);
            }
            let aim = LineAim { end: le.end, hit: q, cutter: None, stop: stop_point(sk, ci, q) };
            Ok(Some((Grow::Line(aim), travel.max(0.0))))
        }
        Some(CurveKind::Arc { .. }) => {
            let Some(ae) = arc_end(sk, ci, toward, cmd)? else { return Ok(None) };
            let angle = (q - ae.centre).angle();
            let mut travel = if ae.at_b { angle - ae.end_angle } else { ae.end_angle - angle }.rem_euclid(TAU);
            // Just behind the growing end is the end itself, not a whole turn round.
            if travel >= TAU - ae.angle_tol {
                travel = 0.0;
            }
            if travel > ae.reach + ae.far_tol {
                return Ok(None);
            }
            let aim = ArcAim {
                end: ae.end,
                far: ae.far,
                at_b: ae.at_b,
                centre: ae.centre,
                radius: ae.r,
                end_angle: ae.end_angle,
                travel,
                hit: q,
                cutter: None,
            };
            Ok(Some((Grow::Arc(aim), travel * ae.r)))
        }
        _ => Ok(None),
    }
}

/// A grow step ready to apply: a line's or an arc's aim.
enum Grow {
    Line(LineAim),
    Arc(ArcAim),
}

/// The lines and circles the two curves lie on, before their ends are checked.
#[derive(Clone, Copy)]
enum Support {
    Line { p: Vec2, d: Vec2 },
    Circle { c: Vec2, r: f64 },
}

fn support(sk: &Sketch, ci: usize, cmd: &str) -> Result<Support> {
    let growable = sk.curves.get(ci).is_some_and(|c| !c.infinite && matches!(c.kind, CurveKind::Line { .. } | CurveKind::Arc { .. }));
    if !growable {
        return Err(bad(cmd, "only lines and arcs can be extended, and an infinite line has no end"));
    }
    match sk.shape(ci) {
        Some(Shape::Line { a, b }) if (b - a).len() > TOL => Ok(Support::Line { p: a, d: b - a }),
        Some(Shape::Line { .. }) => Err(bad(cmd, "a line with no length has no direction to extend")),
        Some(Shape::Round { c, r, .. }) if r.is_finite() && r > 0.0 => Ok(Support::Circle { c, r }),
        _ => Err(bad(cmd, "the curve's geometry is not usable")),
    }
}

/// Where two supports meet: the crossings of two lines, a line and a circle, or two circles. A line
/// or a circle that touches a circle to within rounding meets it at the touching point, as in Trim.
fn support_meets(a: Support, b: Support, cmd: &str) -> Result<Vec<Vec2>> {
    let mut out = Vec::new();
    match (a, b) {
        (Support::Line { p: p1, d: d1 }, Support::Line { p: p2, d: d2 }) => {
            let den = d1.cross(d2);
            if den.abs() <= 1e-12 * d1.len() * d2.len() {
                // Distance of the second line's start from the first line: zero when they are collinear.
                if (p2 - p1).cross(d1).abs() / d1.len() <= TOL * 10.0 {
                    return Err(bad(cmd, "these lines are collinear: they lie on one line and never meet at a point"));
                }
                return Err(bad(cmd, "these lines are parallel: they never meet"));
            }
            out.push(p1 + d1 * ((p2 - p1).cross(d2) / den));
        }
        _ => {
            if let (Support::Circle { c: c1, r: r1 }, Support::Circle { c: c2, r: r2 }) = (a, b)
                && c1.dist(c2) <= TOL
                && (r1 - r2).abs() <= TOL * 10.0
            {
                return Err(bad(cmd, "these arcs lie on one circle: they do not meet at a point"));
            }
            let shape = |s: Support| match s {
                Support::Line { p, d } => Shape::Line { a: p, b: p + d },
                Support::Circle { c, r } => Shape::Round { c, r, start: 0.0, sweep: TAU },
            };
            out = intersections_within(&shape(a), &shape(b), TOL * 10.0);
            // Curves that touch meet at one point, but rounding can leave two crossings a little
            // apart, equally far for both curves. Where the middle of the two lies on both curves,
            // it is the touching point.
            if let [x, y] = out[..] {
                let middle = (x + y) * 0.5;
                if [a, b].into_iter().all(|s| shape(s).dist(middle) <= TOL * 10.0 || matches!(s, Support::Line { .. })) {
                    out = vec![middle];
                }
            }
        }
    }
    Ok(out)
}

/// Extend two lines or arcs of the sketch until they meet, and join their two grown ends there.
/// Each grows from the end `ats` names for it, or from the end nearest the meeting point. Returns
/// the id of the meeting point.
fn extend_pair(sk: &mut Sketch, ids: &[String], ats: Option<[Vec2; 2]>, cmd: &str) -> Result<String> {
    let [id0, id1] = ids else { return Err(bad(cmd, "`curves` must be a list of exactly two curve ids")) };
    let cs = [curve_by_id(sk, id0, cmd)?, curve_by_id(sk, id1, cmd)?];
    if cs[0] == cs[1] {
        return Err(bad(cmd, "`curves` names the same curve twice: give two different curves"));
    }
    for c in cs {
        refuse_offset_ends(sk, c, "extend", cmd)?;
    }
    let sup = [support(sk, cs[0], cmd)?, support(sk, cs[1], cmd)?];
    let cands = support_meets(sup[0], sup[1], cmd)?;
    if cands.is_empty() {
        return Err(bad(cmd, "these curves do not meet: there is no point to extend them to"));
    }
    let toward = |i: usize, q: Vec2| ats.map_or(q, |a| if i == 0 { a[0] } else { a[1] });

    // Each meeting point both curves reach by growing from their chosen ends, with the total length
    // grown. A candidate one curve cannot reach is skipped; its error is kept, and returned only
    // when no candidate works.
    let mut valid: Vec<(Vec2, f64)> = Vec::new();
    let mut first_err = None;
    for q in cands.iter().copied().filter(|q| q.x.is_finite() && q.y.is_finite()) {
        match (reach_to(sk, cs[0], toward(0, q), q, cmd), reach_to(sk, cs[1], toward(1, q), q, cmd)) {
            (Ok(Some((_, l0))), Ok(Some((_, l1)))) => {
                if valid.iter().all(|(x, _)| x.dist(q) > TOL * 10.0) {
                    valid.push((q, l0 + l1));
                }
            }
            (Err(e), _) | (_, Err(e)) => {
                first_err.get_or_insert(e);
            }
            _ => {}
        }
    }
    if valid.is_empty() {
        if let Some(e) = first_err {
            return Err(e);
        }
        return Err(bad(
            cmd,
            "the curves meet only where growing one would shorten it: the meeting point lies on a curve's body or behind its chosen end; pick the other end with `at`, or extend one curve to the point by hand",
        ));
    }
    // The least total growth wins. Two meeting points with the same growth leave no reason to
    // choose one, so that is refused.
    let least = valid.iter().map(|v| v.1).fold(f64::INFINITY, f64::min);
    let best: Vec<Vec2> = valid.iter().filter(|v| v.1 - least <= TOL * 10.0).map(|v| v.0).collect();
    let [q] = best.as_slice() else {
        return Err(bad(cmd, "the curves meet at two points that take the same growth: extend one of them by hand"));
    };
    let q = *q;
    if least <= TOL * 10.0 {
        return Err(bad(cmd, "the two curves already meet there: nothing to extend"));
    }
    // The first grown end becomes the stop of the second, so the second joins it. Each curve's
    // reach is taken again from the sketch as it is by then. The id returned is the joined end.
    let mut joined = String::new();
    for (i, ci) in cs.into_iter().enumerate() {
        let Some((grow, len)) = reach_to(sk, ci, toward(i, q), q, cmd)? else {
            return Err(bad(cmd, "the curves do not meet beyond their ends"));
        };
        let end = match &grow {
            Grow::Line(aim) => aim.end,
            Grow::Arc(aim) => aim.end,
        };
        joined = if len <= TOL * 10.0 {
            sk.points.get(end).map(|p| p.id.clone()).unwrap_or_default()
        } else {
            match grow {
                Grow::Line(aim) => grow_line(sk, ci, aim)?,
                Grow::Arc(aim) => grow_arc(sk, ci, aim)?,
            }
        };
    }
    Ok(joined)
}

fn uses(c: &Curve, p: usize) -> bool {
    c.kind.uses(p)
}

// ---------------------------------------------------------------------------------------------
// Corners: fillet and chamfer

/// A corner drawn as two curves whose ends are separate points held together by a Coincident
/// constraint (a line drawn to where an arc starts, #1208) becomes one shared point, so it can be
/// rounded or cut like a corner drawn through one point. Only a partner held by nothing but that
/// constraint is welded; anything else is left as it is.
fn weld_corner(sk: &mut Sketch, p: &Value) {
    let ends = |sk: &Sketch, c: usize| sk.curves.get(c).and_then(|c| c.kind.ends()).map(|(a, b)| [a, b]);
    let q = if let Some(r) = str_(p, "point") {
        sk.resolve_point(r)
    } else {
        let curve = |k: &str| str_(p, k).and_then(|i| sk.curve_index(i)).and_then(|c| ends(sk, c));
        let (Some(ea), Some(eb)) = (curve("a"), curve("b")) else { return };
        if ea.iter().any(|x| eb.contains(x)) {
            return;
        }
        // The end of `a` held coincident with an end of `b`.
        ea.into_iter().find(|x| {
            sk.constraints
                .iter()
                .any(|k| matches!(k.kind, ConstraintKind::Coincident { p, q } if (p == *x && eb.contains(&q)) || (q == *x && eb.contains(&p))))
        })
    };
    let Some(mut q) = q else { return };
    // Each pass welds one partner; a pass removes a constraint, so this ends.
    for _ in 0..sk.constraints.len() {
        let partner = sk.constraints.iter().find_map(|k| {
            let o = match k.kind {
                ConstraintKind::Coincident { p, q: r } if p == q && r != q => r,
                ConstraintKind::Coincident { p, q: r } if r == q && p != q => p,
                _ => return None,
            };
            // What else holds the partner (a dimension measuring to the corner, #7507) holds
            // the corner instead: the two are one place. Not where that would name the corner
            // twice in one constraint (other than a repeat of this coincidence).
            let twice = sk.constraints.iter().any(|other| {
                let points = other.kind.indices().0;
                !matches!(other.kind, ConstraintKind::Coincident { .. }) && points.contains(&o) && points.contains(&q)
            });
            let linked = (0..sk.curves.len()).any(|c| sk.is_linked_curve(c) && sk.curves.get(c).is_some_and(|x| x.kind.uses(o)));
            // A partner with a place of its own (fixed, or set by an expression) would lose it.
            let placed = sk.points.get(o).is_some_and(|pt| pt.fixed || pt.exprs.is_some());
            (o != 0 && !twice && !linked && !placed).then_some(o)
        });
        let Some(o) = partner else { return };
        for c in sk.curves.iter_mut() {
            c.kind.map_points(&|x| if x == o { q } else { x });
        }
        for k in sk.constraints.iter_mut() {
            k.kind.remap(&|x| Some(if x == o { q } else { x }), &Some);
        }
        // The coincidence, and any repeat of it, now joins the corner to itself.
        sk.constraints.retain(|k| !matches!(k.kind, ConstraintKind::Coincident { p, q: r } if p == r));
        sk.remove_points(&[o]);
        if o < q {
            q -= 1;
        }
    }
}

fn refuse_spatial_corner(sk: &Sketch, p: &Value, cmd: &str) -> Result<()> {
    if ["a", "b"].iter().any(|key| str_(p, key).is_some_and(|id| sk.is_spatial_corner_curve(id))) {
        if cmd == "sketch.fillet" {
            return Err(bad(cmd, "not supported yet: filleting 3D or linked sketch curves, other than two drawn 3D lines that share an end point"));
        }
        return Err(bad(cmd, "not supported yet: chamfering 3D or linked sketch curves"));
    }
    Ok(())
}

/// The curves that are the sides of the corner at point `q`: the ones that end there, with an
/// ellipse's axis (it would round a line into the axis) and a linked curve left out. A construction
/// curve ending there too (a diagonal that centres something) is not one of the corner's sides: it
/// keeps its end on the virtual sharp corner (#1026). Curves of every kind count, so a line, a conic
/// and a construction line make a corner of the line and the conic (#9178).
fn corner_sides(sk: &Sketch, q: usize) -> Vec<usize> {
    let at: Vec<usize> = (0..sk.curves.len())
        .filter(|i| {
            sk.curves.get(*i).is_some_and(|c| c.kind.ends().is_some_and(|(a, b)| a == q || b == q))
                && !sk.is_linked_curve(*i)
                && !sk.is_ellipse_axis(*i)
        })
        .collect();
    if at.len() == 2 { at } else { at.into_iter().filter(|i| sk.curves.get(*i).is_some_and(|c| !c.construction)).collect() }
}

/// Fillets and chamfers refuse a corner on an infinite line (#1359): it has no end there. The point
/// form asks [`corner_sides`], as [`corner`] does, so an infinite construction line anchored at the
/// corner does not refuse it: the corner is the two ordinary lines' (#23688). No side of the corner
/// may be infinite, however many curves meet there.
fn refuse_infinite_corner(sk: &Sketch, p: &Value, cmd: &str) -> Result<()> {
    let infinite = |c: usize| sk.curves.get(c).is_some_and(|c| c.infinite);
    let at_corner = match str_(p, "point").and_then(|r| sk.resolve_point(r)) {
        Some(q) => corner_sides(sk, q).into_iter().any(infinite),
        None => ["a", "b"].iter().any(|k| str_(p, k).and_then(|i| sk.curve_index(i)).is_some_and(infinite)),
    };
    if at_corner { Err(bad(cmd, "an infinite line has no corner to round or cut: make it a normal line first")) } else { Ok(()) }
}

/// Fillets and chamfers refuse a corner of an offset's output that [`release_corner_offsets`]
/// could not release (#2874). The output's ends are recomputed from its source curves on every
/// solve, so a corner cut there would be pulled back to the sharp corner, leaving full circles
/// and an unsolved sketch.
/// A corner (`point` or `a`, `b`) that would change a group member is refused: a group keeps its
/// shape, so its curves change only once it is ungrouped. The corner reaches every curve at its
/// point or at a point held coincident with it, since rounding it welds those points together.
fn refuse_group_corner(sk: &Sketch, p: &Value, cmd: &str) -> Result<()> {
    if sk.groups.is_empty() {
        return Ok(());
    }
    let named: Vec<usize> = ["a", "b"].iter().filter_map(|k| str_(p, k)).filter_map(|id| sk.curve_index(id)).collect();
    // The points held coincident with `at`, through any chain of coincidences.
    let joined = |mut at: Vec<usize>| {
        loop {
            let more: Vec<usize> = sk
                .constraints
                .iter()
                .filter_map(|k| match k.kind {
                    ConstraintKind::Coincident { p, q } if at.contains(&p) && !at.contains(&q) => Some(q),
                    ConstraintKind::Coincident { p, q } if at.contains(&q) && !at.contains(&p) => Some(p),
                    _ => None,
                })
                .collect();
            if more.is_empty() {
                return at;
            }
            at.extend(more);
        }
    };
    let ends = |c: usize| sk.curves.get(c).and_then(|c| c.kind.ends()).map_or(Vec::new(), |(a, b)| vec![a, b]);
    // The corner: the given point, else the end the two curves share, else (curves that only
    // meet once extended) all their ends.
    let at = match str_(p, "point").and_then(|r| sk.resolve_point(r)) {
        Some(point) => joined(vec![point]),
        None => {
            let (a, b) = (named.first().map_or(Vec::new(), |c| ends(*c)), named.get(1).map_or(Vec::new(), |c| ends(*c)));
            let shared: Vec<usize> = a.iter().copied().filter(|e| joined(vec![*e]).iter().any(|q| b.contains(q))).collect();
            joined(if shared.is_empty() { a.into_iter().chain(b).collect() } else { shared })
        }
    };
    let curves: Vec<String> = sk
        .curves
        .iter()
        .enumerate()
        .filter(|(i, c)| named.contains(i) || c.kind.point_ids().iter().any(|q| at.contains(q)))
        .map(|(_, c)| c.id.clone())
        .collect();
    super::sketch_group::refuse_members(sk, &curves, cmd)
}

/// A linked curve (a projection or a text) is made again from its source at every solve, so a
/// fillet or chamfer cut into it came back whole, with the new arc or line left beside it. For a
/// projected side given as `a` or `b`, its link is broken first, as `sketch.break_link` does, so
/// the corner stays. Returns the curves that no longer follow their source. A text would stop
/// being a text and a sketch axis would leave its place, so those are refused. Circles have their
/// own refusals, and a corner given by its point never counts a linked line.
fn break_linked_sides(sk: &mut Sketch, p: &Value, cmd: &str) -> Result<Vec<String>> {
    let mut freed = Vec::new();
    for key in ["a", "b"] {
        let Some(c) = str_(p, key).and_then(|i| sk.curve_index(i)) else { continue };
        let Some(curve) = sk.curves.get(c).filter(|c| !matches!(c.kind, CurveKind::Circle { .. })) else { continue };
        let Some(link) = curve.link.clone() else { continue };
        let id = curve.id.clone();
        if sk.is_text_curve(c) {
            return Err(bad(cmd, format!("`{id}` is text from a link: use Break Link on it first")));
        }
        if sk.cut_source_of(c) || sk.link(&link).is_some_and(|l| matches!(l.source, solidcraft_sketch::LinkSource::SketchAxis { .. })) {
            let again = if cmd == "sketch.fillet" { "Fillet" } else { "Chamfer" };
            return Err(bad(cmd, format!("`{id}` is projected from the model — use Break Link on it, then {again} again")));
        }
        super::sketch_project::refuse_break_link(sk, &link, cmd)?;
        // The hidden sources of cut pieces go with the link, so they are not named.
        let cut = sk.cut_sources();
        let curves = sk.link_curves(&link);
        freed.extend(curves.iter().filter(|c| !cut.get(**c).copied().unwrap_or(false)).filter_map(|c| sk.curves.get(*c).map(|c| c.id.clone())));
        sk.break_link(&link)?;
    }
    Ok(freed)
}

/// What a fillet's or chamfer's reply says of the projected curves whose link it broke.
fn freed_warning(freed: &[String]) -> Option<String> {
    let names = freed.iter().map(|id| format!("`{id}`")).collect::<Vec<_>>().join(", ");
    match freed.len() {
        0 => None,
        1 => Some(format!("{names} no longer follows the model: its link was broken so that the corner stays")),
        _ => Some(format!("{names} no longer follow the model: their link was broken so that the corner stays")),
    }
}

fn refuse_offset_corner(sk: &Sketch, p: &Value, cmd: &str) -> Result<()> {
    let output = |c: usize| sk.curves.get(c).filter(|c| sk.offset_distance(&c.id).is_some()).map(|c| c.id.clone());
    let found = match str_(p, "point").and_then(|r| sk.resolve_point(r)) {
        Some(q) => (0..sk.curves.len()).filter(|c| sk.curves.get(*c).is_some_and(|x| x.kind.uses(q))).find_map(output),
        None => ["a", "b"].iter().find_map(|k| str_(p, k).and_then(|i| sk.curve_index(i)).and_then(output)),
    };
    match found {
        Some(id) => Err(bad(
            cmd,
            format!(
                "`{id}` is an offset, and its corners follow its source curves: round or cut the source corners before offsetting, or break the offset association first"
            ),
        )),
        None => Ok(()),
    }
}

/// The offsets (indices into `sk.offsets`) whose copies include one of the curves `at` and that
/// [`release_offsets`] can turn into ordinary lines and arcs. A feature that takes such a boundary
/// as a profile by the association keeps those curves (`sketch` is the design sketch edited,
/// `None` on a sheet).
fn releasable_copies(sk: &Sketch, doc: &mut solidcraft_doc::Document, sketch: Option<u64>, at: &[String], cmd: &str) -> Result<Vec<usize>> {
    let line_or_arc = |id: &String| {
        sk.curve_index(id).and_then(|i| sk.curves.get(i)).is_some_and(|c| matches!(c.kind, CurveKind::Line { .. } | CurveKind::Arc { .. }))
    };
    let affected: Vec<usize> = sk
        .offsets
        .iter()
        .enumerate()
        .filter(|(_, o)| {
            o.sources.len() == o.topology.as_ref().map_or(o.outputs.len(), |t| t.roles.len())
                && o.outputs.iter().any(|id| at.contains(id))
                && o.outputs.iter().all(line_or_arc)
                && o.sources.iter().all(|(id, _)| line_or_arc(id))
        })
        .map(|(i, _)| i)
        .collect();
    if let Some(sketch) = sketch {
        let associations: Vec<String> =
            affected.iter().filter_map(|i| sk.offsets.get(*i)).filter_map(|o| o.topology.as_ref()).map(|t| t.id.clone()).collect();
        for association in &associations {
            freeze_offset_profiles(doc, sketch, sk, association, cmd)?;
        }
    }
    Ok(affected)
}

/// Extending an offset's copy releases the offset first (#39342), as a trim of a piece of it and a
/// fillet at its corner do: its curves keep following their sources at the offset's distance, and
/// their ends are free to grow. Extending a source leaves its offsets alone: they follow. The ones
/// [`releasable_copies`] leaves out are still refused by [`refuse_offset_ends`].
fn release_extended_copies(
    sk: &mut Sketch,
    doc: &mut solidcraft_doc::Document,
    live_driven: Option<&std::collections::BTreeMap<String, solidcraft_doc::expr::Value>>,
    sketch: Option<u64>,
    at: &[String],
    cmd: &str,
) -> Result<Vec<String>> {
    let affected = releasable_copies(sk, doc, sketch, at, cmd)?;
    release_offsets(sk, doc, live_driven, affected, &|_| false, cmd)
}

/// A fillet or chamfer at a corner of an offset's output releases the offset first (#8903): its
/// curves become ordinary lines and arcs that keep following their sources at the offset's
/// distance (see [`release_offsets`]), so the corner can be cut like any other. An offset of a
/// smooth convex boundary (a rounded outline) is released the same way (#34674): inset past its
/// corner rounds, its corners are sharp, and refusing them left Break as the only way to round
/// them. A feature that takes its boundary as a profile by the association keeps those curves
/// (`sketch` is the design sketch edited, `None` on a sheet). Free-form offsets and chains with
/// circles keep their association, and [`refuse_offset_corner`] still refuses their corners.
fn release_corner_offsets(
    sk: &mut Sketch,
    doc: &mut solidcraft_doc::Document,
    live_driven: Option<&std::collections::BTreeMap<String, solidcraft_doc::expr::Value>>,
    sketch: Option<u64>,
    corners: &[Value],
    cmd: &str,
) -> Result<Vec<String>> {
    let mut at: Vec<String> = Vec::new();
    for q in corners {
        match str_(q, "point").and_then(|r| sk.resolve_point(r)) {
            Some(point) => at.extend(sk.curves.iter().filter(|c| c.kind.uses(point)).map(|c| c.id.clone())),
            None => at.extend(["a", "b"].iter().filter_map(|k| str_(q, k)).map(str::to_string)),
        }
    }
    let affected = releasable_copies(sk, doc, sketch, &at, cmd)?;
    // The points of the corners to cut, by id: the solve before the release can renumber points. No
    // construction line may end there, as a corner with a curved side is refused when one does.
    let joints = coincident_points(sk);
    let joint = |p: usize| joints.get(p).copied().unwrap_or(p);
    let ends = |q: &Value, k: &str| -> Vec<usize> {
        let ends = str_(q, k).and_then(|id| sk.curve_index(id)).and_then(|c| sk.curves.get(c)?.kind.ends());
        ends.map_or(Vec::new(), |(a, b)| vec![joint(a), joint(b)])
    };
    let mut cut = std::collections::BTreeSet::new();
    for q in corners {
        let at = match str_(q, "point").and_then(|r| sk.resolve_point(r)) {
            Some(point) => vec![joint(point)],
            None => {
                let b = ends(q, "b");
                ends(q, "a").into_iter().filter(|p| b.contains(p)).collect()
            }
        };
        cut.extend(sk.points.iter().enumerate().filter(|(i, _)| at.contains(&joint(*i))).map(|(_, p)| p.id.clone()));
    }
    release_offsets(sk, doc, live_driven, affected, &|point| !cut.contains(point), cmd)
}

/// Two lines given as `a` and `b` that share no end are brought to where they meet, so they
/// make a corner to round or cut (#6912, #7759, #7985). Each line's end nearer that point moves
/// onto it: a line that stops short is extended, and one that runs past the other is cut there,
/// losing its shorter piece. Refused when the lines are parallel or meet too far away, and when
/// an end that would move is held by anything else (another curve, a constraint or dimension on
/// it, a fixed or driven position) or its line has a size of its own (a length, an equal or a
/// midpoint), which moving the end would change.
fn meet_lines(sk: &mut Sketch, p: &Value, cmd: &str) -> Result<()> {
    if str_(p, "point").is_some() {
        return Ok(());
    }
    let line = |k: &str| str_(p, k).and_then(|i| sk.curve_index(i));
    let (Some(la), Some(lb)) = (line("a"), line("b")) else { return Ok(()) };
    let ends = |l: usize| match sk.curves.get(l).map(|c| &c.kind) {
        Some(CurveKind::Line { a, b }) => Some((*a, *b)),
        _ => None,
    };
    let (Some((a0, a1)), Some((b0, b1))) = (ends(la), ends(lb)) else { return Ok(()) };
    if la == lb || [a0, a1].iter().any(|x| *x == b0 || *x == b1) {
        return Ok(());
    }
    let (Some(p0), Some(p1), Some(q0), Some(q1)) = (sk.point(a0), sk.point(a1), sk.point(b0), sk.point(b1)) else { return Ok(()) };
    let (da, db) = (p1 - p0, q1 - q0);
    let den = da.cross(db);
    if den.abs() <= 1e-9 * da.len() * db.len() {
        return Err(bad(cmd, "the lines are parallel"));
    }
    // Where they meet, as a fraction along each line from its first end.
    let (t, u) = ((q0 - p0).cross(db) / den, (q0 - p0).cross(da) / den);
    let meet = p0 + da * t;
    if !(meet.is_finite() && meet.len() < 1e7) {
        return Err(bad(cmd, "the lines meet too far away"));
    }
    // The end on the shorter side of the meeting point moves (the nearer end, for a line that
    // stops short of it).
    let (na, nb) = (if t >= 0.5 { a1 } else { a0 }, if u >= 0.5 { b1 } else { b0 });
    // An end already at the meeting point does not move, so what holds it does not matter.
    let at_meet = |sk: &Sketch, e: usize| sk.point(e).is_some_and(|q| q.dist(meet) <= 1e-9 * (1.0 + meet.len()));
    for (l, e) in [(la, na), (lb, nb)] {
        if at_meet(sk, e) {
            continue;
        }
        let id = sk.curves.get(l).map(|c| c.id.clone()).unwrap_or_default();
        let other_curve = sk.curves.iter().enumerate().any(|(i, c)| i != l && c.kind.uses(e));
        let positioned = sk.points.get(e).is_some_and(|q| q.fixed || q.exprs.is_some() || q.link.is_some());
        let held = sk.constraints.iter().any(|k| k.kind.refers_to_point(e) && !places_line_by_end(sk, l, e, &k.kind));
        if e == 0 || other_curve || positioned || sk.is_linked_curve(l) || held {
            return Err(bad(cmd, format!("`{id}` doesn't reach the other line, and its end that would move there is held by other geometry")));
        }
        let sized = sk.constraints.iter().any(|k| matches!(k.kind, ConstraintKind::Length { l: x, .. } if x == l) || side_relation(&k.kind, l));
        if sized {
            return Err(bad(cmd, format!("`{id}` doesn't reach the other line, and its length is held: extending or cutting it would change that")));
        }
    }
    // A distance that places the whole line leaves its end free to move to the corner (#24878).
    for (l, e) in [(la, na), (lb, nb)] {
        if !at_meet(sk, e) {
            keep_line_distances(sk, l, e);
        }
    }
    for e in [na, nb] {
        if let Some(q) = sk.points.get_mut(e) {
            q.pos = meet;
        }
    }
    // One corner point: b's moved end becomes a's, and what held b's end holds the corner. The
    // sketch origin is never the one merged away: it stays the corner, so what else ends there
    // keeps sharing it.
    let (keep, gone) = if nb == 0 { (nb, na) } else { (na, nb) };
    let placed = |sk: &Sketch, e: usize| sk.points.get(e).map(|q| (q.exprs.clone(), q.link.clone())).unwrap_or_default();
    let (keep_placed, gone_placed) = (placed(sk, keep), placed(sk, gone));
    // The merged-away end's placement must be one the kept end already has, or take on (the
    // origin takes on none).
    fn clash<T: PartialEq>(keep_is_origin: bool, k: &Option<T>, g: &Option<T>) -> bool {
        g.is_some() && (keep_is_origin || k.is_some()) && k != g
    }
    // Nor may one end bring an expression placement and the other a link: the expressions would
    // overwrite where the linked model vertex moves the corner to.
    let kinds = |(e, l): &(Option<Box<solidcraft_sketch::PointExprs>>, Option<String>)| (e.is_some(), l.is_some());
    let mixed = |a: (bool, bool), b: (bool, bool)| a == (true, false) && b == (false, true);
    let (keep_kinds, gone_kinds) = (kinds(&keep_placed), kinds(&gone_placed));
    if clash(keep == 0, &keep_placed.0, &gone_placed.0)
        || clash(keep == 0, &keep_placed.1, &gone_placed.1)
        || mixed(keep_kinds, gone_kinds)
        || mixed(gone_kinds, keep_kinds)
    {
        return Err(bad(
            cmd,
            "the lines' ends at the corner are each placed by their own expressions or reference, and one corner point can't follow both",
        ));
    }
    if let Some(held) = sk.points.get(gone).map(|q| (q.fixed, q.exprs.clone(), q.link.clone()))
        && let Some(q) = sk.points.get_mut(keep)
    {
        q.fixed |= held.0;
        if q.exprs.is_none() {
            q.exprs = held.1;
        }
        if q.link.is_none() {
            q.link = held.2;
        }
    }
    for c in sk.curves.iter_mut() {
        c.kind.map_points(&|x| if x == gone { keep } else { x });
    }
    // Only a constraint the move changed can now repeat another: such a repeat is said once. Equal
    // constraints elsewhere in the sketch are not this fillet's to touch.
    let mut moved: Vec<(solidcraft_sketch::Constraint, bool)> = Vec::with_capacity(sk.constraints.len());
    for mut k in std::mem::take(&mut sk.constraints) {
        let before = k.kind.clone();
        k.kind.remap(&|x| Some(if x == gone { keep } else { x }), &Some);
        let changed = k.kind != before;
        moved.push((k, changed));
    }
    let same = |a: &solidcraft_sketch::Constraint, b: &solidcraft_sketch::Constraint| a.kind == b.kind && a.param == b.param;
    let repeats: Vec<bool> = moved
        .iter()
        .enumerate()
        .map(|(i, (k, changed))| *changed && moved.iter().enumerate().any(|(j, (o, o_changed))| j != i && same(k, o) && (j < i || !*o_changed)))
        .collect();
    let kept: Vec<solidcraft_sketch::Constraint> = moved.into_iter().zip(repeats).filter(|(_, repeat)| !repeat).map(|((k, _), _)| k).collect();
    sk.constraints = kept;
    sk.remove_points(&[gone]);
    Ok(())
}

/// Whether curve `c` is an editable line or arc that can be split or trimmed at a corner.
fn editable_line_or_arc(sk: &Sketch, c: usize) -> Option<(usize, usize)> {
    if sk.is_linked_curve(c) || sk.is_ellipse_axis(c) {
        return None;
    }
    let curve = sk.curves.get(c)?;
    if curve.infinite || sk.offset_distance(&curve.id).is_some() {
        return None;
    }
    match curve.kind {
        CurveKind::Line { a, b } | CurveKind::Arc { a, b, .. } => Some((a, b)),
        _ => None,
    }
}

/// Whether endpoint `e` of curve `ci` is attached to another curve or pinned in place.
fn end_attached(sk: &Sketch, ci: usize, e: usize) -> bool {
    e == 0
        || sk.curves.iter().enumerate().any(|(i, c)| i != ci && c.kind.uses(e))
        || sk.points.get(e).is_some_and(|q| q.fixed || q.exprs.is_some() || q.link.is_some())
}

/// Whether the non-filleted side of `ci` past `t` is a free overhang that can be discarded cleanly.
fn other_piece_is_free_overhang(sk: &Sketch, ci: usize, sh: &Shape, t: f64, keep_first: bool) -> bool {
    let Some((end0, end1)) = editable_line_or_arc(sk, ci) else { return false };
    let other_end = if keep_first { end1 } else { end0 };
    if end_attached(sk, ci, other_end) {
        return false;
    }
    if sk.constraints.iter().any(|k| !k.driven && k.kind.refers_to_point(other_end)) {
        return false;
    }
    let at_t = sh.point(t);
    for (_, pos) in boundary_points(sk, ci) {
        if pos.dist(at_t) <= BREAK_GAP {
            continue;
        }
        if let Some(pt) = on_bounded(sh, pos)
            && (pt < t) != keep_first
        {
            return false;
        }
    }
    true
}

/// Pick which side of `ci` (piece 0 before `t`, or piece 1 after `t`) forms the corner to round:
/// an attached side wins over a free overhang, otherwise the longer piece wins; `far_end` flips it.
fn choose_keep_first(sk: &Sketch, ci: usize, sh: &Shape, t: f64, far_end: bool) -> bool {
    let Some((end0, end1)) = editable_line_or_arc(sk, ci) else { return !far_end };
    let (att0, att1) = (end_attached(sk, ci, end0), end_attached(sk, ci, end1));
    let (t0, t1) = sh.range();
    let default_first = match (att0, att1) {
        (true, false) => true,
        (false, true) => false,
        _ => t - t0 >= t1 - t,
    };
    if far_end { !default_first } else { default_first }
}

/// Split curve `ci` at interior parameter `t`, keeping the chosen side on `ci` (so it retains its
/// curve id and radius constraints) and ending it on `shared_end` (or on the new split point).
/// Discards the other piece when it is a free overhang; otherwise keeps it attached to the corner
/// and moves any full-side `Equal` / `Midpoint` constraints onto a construction support line
/// before splitting. Returns the corner point's index and the ids of any moved constraints.
fn split_or_trim_at(sk: &mut Sketch, ci: usize, t: f64, shared_end: Option<usize>, keep_first: bool, cmd: &str) -> Result<(usize, Vec<String>)> {
    let sh = sk.shape(ci).ok_or_else(|| bad(cmd, "curve"))?;
    let discard_other = other_piece_is_free_overhang(sk, ci, &sh, t, keep_first);
    let is_line = matches!(sk.curves.get(ci).map(|c| &c.kind), Some(CurveKind::Line { .. }));
    // Preserve full-side `Equal` / `Midpoint` relations on a construction copy of the original
    // side before `release_extent` drops or downgrades them, whenever both original endpoints stay.
    let moved = if is_line && !discard_other { keep_side_relations(sk, ci)? } else { Vec::new() };
    loosen_along(sk, ci);
    release_extent(sk, ci);
    let tangencies = endpoint_tangencies(sk, ci);
    let (pieces, pts) = split_at(sk, ci, &[t], cmd)?;
    let second = pieces.get(1).copied().ok_or_else(|| bad(cmd, "curve"))?;
    let mid = pts.first().copied().ok_or_else(|| bad(cmd, "point"))?;
    if !keep_first {
        let ka = sk.curves.get(ci).map(|c| c.kind.clone());
        let kb = sk.curves.get(second).map(|c| c.kind.clone());
        if let (Some(ka), Some(kb)) = (ka, kb) {
            if let Some(c) = sk.curves.get_mut(ci) {
                c.kind = kb;
            }
            if let Some(c) = sk.curves.get_mut(second) {
                c.kind = ka;
            }
        }
    }
    rebind_endpoint_tangencies(sk, ci, &pieces, &tangencies);
    let corner_pt = if let Some(q) = shared_end {
        for &piece in &pieces {
            if let Some(c) = sk.curves.get_mut(piece) {
                c.kind.map_points(&|x| if x == mid { q } else { x });
            }
        }
        sk.remove_points(&[mid]);
        q
    } else {
        mid
    };
    let corner_id = sk.points.get(corner_pt).map(|pt| pt.id.clone()).unwrap_or_default();
    if discard_other {
        rebind_attached_points(sk, ci, &[ci]);
        sk.remove_curves(&[second]);
    } else {
        rebind_attached_points(sk, ci, &pieces);
        if is_line {
            tie(sk, &pieces)?;
        }
    }
    Ok((sk.resolve_point(&corner_id).unwrap_or(corner_pt), moved))
}

/// Bring a line or arc that ends on another line or arc's middle (a T-junction left by Trim,
/// #28556), or an arc crossing another line or arc, to a shared corner point so `fillet_corner` /
/// `round_corner` can round it. Returns the two curve ids naming the corner and any full-side
/// constraint ids moved to construction support geometry when it split or trimmed a curve.
fn meet_touching_or_crossing(sk: &mut Sketch, p: &Value, far_end: bool, cmd: &str) -> Result<Option<(String, String, Vec<String>)>> {
    if let Some(r) = str_(p, "point") {
        let Some(q) = sk.resolve_point(r) else { return Ok(None) };
        let Some(pq) = sk.point(q) else { return Ok(None) };
        let sides = corner_sides(sk, q);
        let [stem] = sides[..] else { return Ok(None) };
        if editable_line_or_arc(sk, stem).is_none() {
            return Ok(None);
        }
        let mut hits: Vec<(usize, f64)> = (0..sk.curves.len())
            .filter(|&c| c != stem && editable_line_or_arc(sk, c).is_some())
            .filter_map(|c| Some((c, sk.shape(c)?.param_on(pq, BREAK_GAP)?)))
            .collect();
        if hits.len() > 1 {
            let solid: Vec<_> = hits.iter().copied().filter(|(c, _)| sk.curves.get(*c).is_some_and(|cv| !cv.construction)).collect();
            if !solid.is_empty() {
                hits = solid;
            }
        }
        if hits.len() > 1 {
            let pinned: Vec<_> = hits
                .iter()
                .copied()
                .filter(|(c, _)| {
                    sk.constraints.iter().any(|k| !k.driven && matches!(k.kind, ConstraintKind::PointOnCurve { p: x, c: y } if x == q && y == *c))
                })
                .collect();
            if !pinned.is_empty() {
                hits = pinned;
            }
        }
        let [(bar, t_bar)] = hits[..] else { return Ok(None) };
        let stem_id = sk.curves.get(stem).map(|c| c.id.clone()).unwrap_or_default();
        let bar_id = sk.curves.get(bar).map(|c| c.id.clone()).unwrap_or_default();
        super::sketch_group::refuse_members(sk, std::slice::from_ref(&bar_id), cmd)?;
        let Some(sh_bar) = sk.shape(bar) else { return Ok(None) };
        let keep_first = choose_keep_first(sk, bar, &sh_bar, t_bar, far_end);
        let (_, moved) = split_or_trim_at(sk, bar, t_bar, Some(q), keep_first, cmd)?;
        return Ok(Some((stem_id, bar_id, moved)));
    }

    let (Some(id_a), Some(id_b)) = (str_(p, "a"), str_(p, "b")) else { return Ok(None) };
    let (Some(ca), Some(cb)) = (sk.curve_index(id_a), sk.curve_index(id_b)) else { return Ok(None) };
    if ca == cb {
        return Ok(None);
    }
    let (Some((a0, a1)), Some((b0, b1))) = (editable_line_or_arc(sk, ca), editable_line_or_arc(sk, cb)) else { return Ok(None) };
    if [a0, a1].iter().any(|e| *e == b0 || *e == b1) {
        return Ok(None);
    }
    let (Some(sa), Some(sb)) = (sk.shape(ca), sk.shape(cb)) else { return Ok(None) };
    let both_lines = matches!(sk.curves.get(ca).map(|c| &c.kind), Some(CurveKind::Line { .. }))
        && matches!(sk.curves.get(cb).map(|c| &c.kind), Some(CurveKind::Line { .. }));
    // Two lines touch where profiles say they do (#34795): a solved sketch can leave an end a few
    // millionths of a millimetre off the other line, more than `BREAK_GAP` but within `END_TOL`.
    let touch = if both_lines { END_TOL } else { BREAK_GAP };

    // Case 0: an end of each line within `touch` of the other (a line Break split at the corner,
    // #34795) are one corner: the two ends become one point, and the corner is rounded as usual.
    if both_lines {
        let near = [a0, a1]
            .into_iter()
            .flat_map(|ea| [b0, b1].into_iter().map(move |eb| (ea, eb)))
            .filter_map(|(ea, eb)| Some((ea, eb, sk.point(ea)?.dist(sk.point(eb)?))))
            .filter(|(_, _, d)| *d <= touch)
            .min_by(|x, y| x.2.total_cmp(&y.2));
        if let Some((ea, eb, _)) = near
            && (super::sketch::merge_points(sk, eb, ea).is_some() || super::sketch::merge_points(sk, ea, eb).is_some())
        {
            return Ok(None);
        }
    }

    // Case 1: T-junction — an end of one curve lies on the interior of the other.
    let end_on = |ends: [usize; 2], target_shape: &Shape| -> Option<(usize, f64)> {
        // Near enough within `touch`, but kept clear of the other curve's ends by `BREAK_GAP` as
        // before: the end's foot on the curve must lie in its middle.
        ends.into_iter().find_map(|e| {
            let q = sk.point(e)?;
            (target_shape.dist(q) <= touch).then_some(())?;
            Some((e, target_shape.param_on(target_shape.project(q), BREAK_GAP)?))
        })
    };
    let junction = end_on([a0, a1], &sb).map(|(q, t)| (cb, q, t)).or_else(|| end_on([b0, b1], &sa).map(|(q, t)| (ca, q, t)));
    if let Some((bar, q, t_bar)) = junction {
        let Some(sh_bar) = sk.shape(bar) else { return Ok(None) };
        let keep_first = choose_keep_first(sk, bar, &sh_bar, t_bar, far_end);
        // For two lines with a free overhang, leave `meet_lines` in charge so length-held refusals
        // and messages stay unchanged.
        if both_lines && other_piece_is_free_overhang(sk, bar, &sh_bar, t_bar, keep_first) {
            return Ok(None);
        }
        let (_, moved) = split_or_trim_at(sk, bar, t_bar, Some(q), keep_first, cmd)?;
        return Ok(Some((id_a.to_string(), id_b.to_string(), moved)));
    }

    // Case 2: an arc crossing another line or arc in both curves' interiors.
    if both_lines {
        return Ok(None);
    }
    let mut hits: Vec<(Vec2, f64, f64)> = Vec::new();
    for x in intersections_within(&sa, &sb, TOL * 10.0) {
        if let (Some(ta), Some(tb)) = (sa.param_on(x, BREAK_GAP), sb.param_on(x, BREAK_GAP))
            && !hits.iter().any(|(o, _, _)| o.dist(x) <= BREAK_GAP)
        {
            hits.push((x, ta, tb));
        }
    }
    if hits.is_empty() {
        return Ok(None);
    }
    let (_, ta, tb) = if far_end && hits.len() > 1 { hits[1] } else { hits[0] };
    let keep_a = choose_keep_first(sk, ca, &sa, ta, false);
    let keep_b = choose_keep_first(sk, cb, &sb, tb, false);
    let (q, mut moved) = split_or_trim_at(sk, ca, ta, None, keep_a, cmd)?;
    let cb = sk.curve_index(id_b).ok_or_else(|| bad(cmd, "curve"))?;
    let (_, moved_b) = split_or_trim_at(sk, cb, tb, Some(q), keep_b, cmd)?;
    moved.extend(moved_b);
    Ok(Some((id_a.to_string(), id_b.to_string(), moved)))
}

/// What a curve is called in a message about a corner's sides.
pub(super) fn kind_name(c: &Curve) -> &'static str {
    match c.kind {
        CurveKind::Line { .. } => "a line",
        CurveKind::Arc { .. } => "an arc",
        CurveKind::Circle { .. } => "a circle",
        CurveKind::Ellipse { .. } => "an ellipse",
        CurveKind::Conic { .. } => "a conic",
        CurveKind::Spline { periodic: true, .. } => "a closed spline",
        CurveKind::Spline { control: true, .. } => "a control point spline",
        CurveKind::Spline { .. } => "a fit point spline",
    }
}

/// Whether curve `c` can be a side of a corner the command rounds or cuts: lines, arcs, conics
/// and open splines (a fillet's curved ones go to `round_corner` and `round_freeform_corner`, a
/// chamfer's to `chamfer_freeform_corner`).
fn takes_side(sk: &Sketch, c: usize, _cmd: &str) -> bool {
    sk.curves.get(c).is_some_and(|c| {
        matches!(c.kind, CurveKind::Line { .. } | CurveKind::Arc { .. } | CurveKind::Conic { .. } | CurveKind::Spline { periodic: false, .. })
    })
}

/// The refusal of a corner whose side `c` is of a kind the command does not round or cut. The
/// message names the curve and its kind.
fn wrong_side(sk: &Sketch, c: usize, cmd: &str) -> crate::EngineError {
    let curve = sk.curves.get(c);
    let what = curve.map(kind_name).unwrap_or("no curve");
    let id = curve.map(|c| c.id.as_str()).unwrap_or("?");
    if cmd == "sketch.fillet" {
        bad(cmd, format!("fillets work on lines, arcs, conics and open splines: `{id}` is {what}"))
    } else {
        bad(cmd, format!("chamfers work on lines, arcs, conics and open splines: `{id}` is {what}"))
    }
}

/// The refusal of corner point `q` where the lines alone make no corner. It names the first
/// curve at the corner (one that ends there, or a closed curve that runs through it) of a kind
/// the command does not take. Otherwise the corner joins too many or too few curves (named as
/// lines when all of them are lines, as before fillets took conics and splines).
fn not_two_lines(sk: &Sketch, q: usize, cmd: &str) -> crate::EngineError {
    let pq = sk.point(q);
    let through =
        |i: usize| pq.is_some_and(|pq| sk.exact_pieces(i).iter().any(|s| s.point_at(s.closest_param(pq)).dist(pq) <= 1e-9 * (1.0 + pq.len())));
    let reaches = |i: usize| {
        sk.curves.get(i).is_some_and(|c| match c.kind.ends() {
            Some((a, b)) => a == q || b == q,
            None => c.kind.uses(q) && through(i),
        })
    };
    let at: Vec<usize> = (0..sk.curves.len()).filter(|i| !sk.is_linked_curve(*i) && !sk.is_ellipse_axis(*i) && reaches(*i)).collect();
    let counted: Vec<usize> =
        if at.len() == 2 { at.clone() } else { at.iter().copied().filter(|i| sk.curves.get(*i).is_some_and(|c| !c.construction)).collect() };
    // Curves that reach the corner but do not count as its sides, named so the refusal explains them (#31467).
    let named = |is: Vec<usize>| is.iter().filter_map(|i| sk.curves.get(*i).map(|c| format!("`{}`", c.id))).collect::<Vec<_>>().join(", ");
    let linked = named((0..sk.curves.len()).filter(|i| sk.is_linked_curve(*i) && !sk.is_ellipse_axis(*i) && reaches(*i)).collect());
    let construction = named(at.iter().copied().filter(|i| !counted.contains(i)).collect());
    let mut left_out = String::new();
    if !linked.is_empty() {
        let be = if linked.contains(", ") { "are" } else { "is" };
        left_out += &format!("; {linked} {be} projected from the model and not counted (use Break Link first)");
    }
    if !construction.is_empty() {
        left_out += &format!("; construction {construction} not counted when more than two curves meet here");
    }
    let at = counted;
    let lines = at.iter().all(|i| sk.curves.get(*i).is_some_and(|c| matches!(c.kind, CurveKind::Line { .. })));
    let meet = what_meets(sk, q, &at, if lines { "lines" } else { "curves" });
    match at.into_iter().find(|i| !takes_side(sk, *i, cmd)) {
        Some(wrong) => wrong_side(sk, wrong, cmd),
        None if !lines => bad(cmd, format!("the corner must join exactly two curves (or give the two curves as `a` and `b`){meet}{left_out}")),
        None => bad(cmd, format!("the corner must join exactly two lines (or give the two lines as `a` and `b`){meet}{left_out}")),
    }
}

/// What a refused corner `q` joins where the sketch looks right (#37206), to follow the refusal:
/// the `at` of more than two, with one that lies on another and so can't be seen, or the only
/// one, with the ends that touch it without being tied to it. Empty where neither is so.
fn what_meets(sk: &Sketch, q: usize, at: &[usize], what: &str) -> String {
    /// Curves named at most.
    const NAMED: usize = 6;
    let id = |i: usize| sk.curves.get(i).map(|c| format!("`{}`", c.id)).unwrap_or_default();
    let names = |is: &[usize]| {
        let more = if is.len() > NAMED { ", …" } else { "" };
        is.iter().take(NAMED).map(|i| id(*i)).collect::<Vec<_>>().join(", ") + more
    };
    let Some((pq, corner)) = sk.point(q).zip(sk.points.get(q).map(|p| p.id.as_str())) else { return String::new() };
    if at.len() > 2 {
        let mut out = format!("; {} {what} meet at `{corner}`: {}", at.len(), names(at));
        // A line from the corner whose far end is on another line there lies on it.
        let lines: Vec<(usize, usize)> = at
            .iter()
            .take(50)
            .filter_map(|&i| match sk.curves.get(i)?.kind {
                CurveKind::Line { a, b } => Some((i, if a == q { b } else { a })),
                _ => None,
            })
            .collect();
        let reaches = |far: usize, j: usize| sk.point(far).is_some_and(|p| sk.exact_pieces(j).iter().any(|s| s.distance_to(p) <= END_TOL));
        let hidden = lines.iter().find_map(|&(i, far)| lines.iter().find(|&&(j, _)| j != i && reaches(far, j)).map(|&(j, _)| (i, j)));
        if let Some((on, under)) = hidden {
            out += &format!("; {} lies on {}", id(on), id(under));
        }
        return out;
    }
    let &[only] = at else { return String::new() };
    // The points tied to the corner, one through another, as Tie Loose Ends counts them: ends drawn
    // from the origin are each tied to it, and so to each other.
    let ties: Vec<(usize, usize)> = sk
        .constraints
        .iter()
        .filter_map(|k| match k.kind {
            ConstraintKind::Coincident { p, q } => Some((p, q)),
            _ => None,
        })
        .collect();
    let beside = |e: usize| ties.iter().filter_map(move |&(p, r)| if p == e { Some(r) } else { (r == e).then_some(p) });
    let mut place = std::collections::BTreeSet::from([q]);
    let mut next = vec![q];
    while let Some(e) = next.pop() {
        next.extend(beside(e).filter(|r| place.insert(*r)));
    }
    // The curves with an end at the corner's place that isn't its point, by whether that end is
    // tied to it.
    let (mut tied, mut untied, mut ends) = (Vec::new(), Vec::new(), Vec::new());
    for (i, c) in sk.curves.iter().enumerate() {
        let Some((a, b)) = c.kind.ends().filter(|(a, b)| !c.construction && *a != q && *b != q) else { continue };
        if sk.is_linked_curve(i) || sk.is_ellipse_axis(i) {
            continue;
        }
        let near = |e: &usize| sk.point(*e).is_some_and(|pe| pe.dist(pq) <= END_TOL);
        match [a, b].into_iter().find(near) {
            Some(e) if place.contains(&e) => {
                tied.push(i);
                ends.push(e);
            }
            Some(_) => untied.push(i),
            None => {}
        }
    }
    let mut meets = Vec::new();
    if !tied.is_empty() {
        let end = if tied.len() == 1 { "ends" } else { "end" };
        // The point that ties them, when it is none of their ends.
        let via = beside(q).find(|p| !ends.contains(p)).and_then(|p| sk.points.get(p));
        let how = via.map_or("tied to it".to_string(), |p| format!("tied through `{}`", p.id));
        meets.push(format!("{} {end} at the same place, {how} (give the two {what} as `a` and `b`)", names(&tied)));
    }
    if !untied.is_empty() {
        let (end, be) = if untied.len() == 1 { ("ends", "isn't") } else { ("end", "aren't") };
        meets.push(format!("{} {end} at the same place but {be} tied to it (use Tie Loose Ends first)", names(&untied)));
    }
    if meets.is_empty() {
        return String::new();
    }
    format!("; only {} ends at `{corner}`: {}", id(only), meets.join("; "))
}

/// A corner of two lines: (line a, line b, corner point, far end of a, far end of b). A fillet
/// with an arc, a conic or a control point spline as a side goes on to `round_freeform_corner`
/// and `round_corner` after this error.
fn corner(sk: &Sketch, p: &Value, cmd: &str) -> Result<(usize, usize, usize, usize, usize)> {
    let ends = |l: usize| match sk.curves.get(l).map(|c| &c.kind) {
        Some(CurveKind::Line { a, b }) => Some((*a, *b)),
        _ => None,
    };
    let (la, lb) = if let Some(r) = str_(p, "point") {
        let q = sk.resolve_point(r).ok_or_else(|| bad(cmd, format!("unknown point `{r}`")))?;
        let lines: Vec<usize> = corner_sides(sk, q).into_iter().filter(|i| ends(*i).is_some()).collect();
        match lines[..] {
            [a, b] => (a, b),
            _ => return Err(not_two_lines(sk, q, cmd)),
        }
    } else {
        let a = str_(p, "a").and_then(|i| sk.curve_index(i)).ok_or_else(|| bad(cmd, "`a` must be a line"))?;
        let b = str_(p, "b").and_then(|i| sk.curve_index(i)).ok_or_else(|| bad(cmd, "`b` must be a line"))?;
        if sk.is_ellipse_axis(a) || sk.is_ellipse_axis(b) {
            return Err(bad(cmd, "an ellipse's axis is not a side of a corner"));
        }
        if let Some(wrong) = [a, b].into_iter().find(|c| !takes_side(sk, *c, cmd)) {
            return Err(wrong_side(sk, wrong, cmd));
        }
        (a, b)
    };
    // Past here a side that is not a line is one a fillet takes: an arc, a conic or a spline
    // that shares no end with the other side, when `round_corner` and `round_freeform_corner`
    // find no corner either.
    let (a0, a1) = ends(la).ok_or_else(|| bad(cmd, "the curves must share a corner point"))?;
    let (b0, b1) = ends(lb).ok_or_else(|| bad(cmd, "the curves must share a corner point"))?;
    let shared = [a0, a1].into_iter().find(|x| *x == b0 || *x == b1).ok_or_else(|| bad(cmd, "the lines must share a corner point"))?;
    let fa = if a0 == shared { a1 } else { a0 };
    let fb = if b0 == shared { b1 } else { b0 };
    Ok((la, lb, shared, fa, fb))
}

/// A corner given as `{a, b}` names two curves of the sketch, and two different ones. Said before
/// the corner is worked out, so a curve that is not there, or the same curve twice, is not
/// reported as a line that "must be a line", lines that are "parallel" or a radius that "does not fit".
fn check_corner_curves(sk: &Sketch, p: &Value, cmd: &str) -> Result<()> {
    if str_(p, "point").is_some() {
        return Ok(());
    }
    // 3D and linked curves have their own refusals, whichever side they are on: both ids are
    // looked at before either is called missing.
    if ["a", "b"].into_iter().filter_map(|key| str_(p, key)).any(|id| sk.is_spatial_corner_curve(id)) {
        return Ok(());
    }
    let mut found = Vec::new();
    for key in ["a", "b"] {
        if let Some(id) = str_(p, key) {
            found.push(sk.curve_index(id).ok_or_else(|| bad(cmd, format!("unknown curve `{id}`")))?);
        }
    }
    if let [a, b] = found[..]
        && a == b
    {
        return Err(bad(cmd, "`a` and `b` must be two different curves"));
    }
    Ok(())
}

/// Replace the corner end of line `l` with point `np`.
fn reattach(sk: &mut Sketch, l: usize, corner: usize, np: usize) {
    if let Some(Curve { kind: CurveKind::Line { a, b }, .. }) = sk.curves.get_mut(l) {
        if *a == corner {
            *a = np;
        } else if *b == corner {
            *b = np;
        }
    }
}

/// A relation that measures the whole line before a corner cuts it back.
pub(super) fn side_relation(k: &ConstraintKind, line: usize) -> bool {
    matches!(*k, ConstraintKind::Equal { a, b } if a == line || b == line)
        || matches!(*k, ConstraintKind::Midpoint { l, .. } | ConstraintKind::EqualLineArc { a: l, .. } if l == line)
}

/// Equal lengths and midpoints describe the original side, not its shortened tangent
/// segment. Keep that side as construction geometry sharing the original corner points.
/// Later corner cuts retain those points through `keep_corner`, so this also works when
/// the other end is rounded in a separate command.
fn keep_side_relations(sk: &mut Sketch, line: usize) -> Result<Vec<String>> {
    if !sk.constraints.iter().any(|k| side_relation(&k.kind, line)) {
        return Ok(Vec::new());
    }
    let Some(CurveKind::Line { a, b }) = sk.curves.get(line).map(|c| c.kind.clone()) else { return Ok(Vec::new()) };
    let support = sk.add_line_pts(a, b, None)?;
    if let Some(c) = sk.curves.get_mut(support) {
        c.construction = true;
    }
    let mut moved = Vec::new();
    for k in &mut sk.constraints {
        if !side_relation(&k.kind, line) {
            continue;
        }
        match &mut k.kind {
            ConstraintKind::Equal { a, b } => {
                if *a == line {
                    *a = support;
                }
                if *b == line {
                    *b = support;
                }
            }
            ConstraintKind::Midpoint { l, .. } | ConstraintKind::EqualLineArc { a: l, .. } => *l = support,
            _ => {}
        }
        moved.push(k.id.clone());
    }
    Ok(moved)
}

/// What became of a rounded or cut corner's point: kept as a virtual sharp corner (its id),
/// and the constraints and dimensions that now measure to it.
#[derive(Default)]
struct CornerKept {
    virtual_corner: Option<String>,
    moved: Vec<String>,
    /// The lines the fillet's radius used up, and the constraints removed with them (id, kind).
    used_up: Vec<UsedUpLine>,
    dropped: Vec<(String, &'static str)>,
    /// The constraints holding a point on such a line that moved to its construction line (id, kind).
    carried: Vec<(String, &'static str)>,
}

/// Keep corner point `c` of curves `ca`, `cb` (whose corner ends were just moved to `na`, `nb`)
/// when anything measures to it or places it: a constraint or dimension on the point, the length
/// of either line, a fixed or expression-driven position, or it is the origin or still ends another
/// curve. It stays as a virtual sharp corner, held on both curves' extensions (their
/// intersection), and the line lengths become distances from the far end to it, so the part
/// keeps its size. `retain` also keeps an unmeasured corner for new chamfer dimensions.
/// Otherwise None: the caller removes the point.
fn keep_corner(sk: &mut Sketch, c: usize, [(ca, na), (cb, nb)]: [(usize, usize); 2], retain: bool) -> Result<Option<CornerKept>> {
    let used = sk.curves.iter().any(|x| uses(x, c));
    let mut moved: Vec<String> = sk.constraints.iter().filter(|k| k.kind.refers_to_point(c)).map(|k| k.id.clone()).collect();
    for k in sk.constraints.iter_mut() {
        let ConstraintKind::Length { l, value } = k.kind else { continue };
        let new_end = if l == ca {
            na
        } else if l == cb {
            nb
        } else {
            continue;
        };
        let Some(CurveKind::Line { a, b }) = sk.curves.get(l).map(|x| &x.kind) else { continue };
        // Same direction as the line, so the dimension keeps its side and text place.
        k.kind = if *a == new_end { ConstraintKind::Distance { p: c, q: *b, value } } else { ConstraintKind::Distance { p: *a, q: c, value } };
        moved.push(k.id.clone());
    }
    let positioned = sk.points.get(c).is_some_and(|pt| pt.fixed || pt.exprs.is_some());
    if !retain && moved.is_empty() && !used && c != 0 && !positioned {
        return Ok(None);
    }
    for cu in [ca, cb] {
        let k = ConstraintKind::PointOnCurve { p: c, c: cu };
        if !sk.constraints.iter().any(|x| x.kind == k) {
            add_c(sk, k)?;
        }
    }
    // A point of its own now: `l1.end` names the line's new end, not the virtual corner.
    let virtual_corner = if used || c == 0 {
        None
    } else {
        let id = sk.fresh("corner")?;
        if let Some(pt) = sk.points.get_mut(c) {
            let old = std::mem::replace(&mut pt.id, id.clone());
            // A pattern copy's corner, or the original's, stays in its pattern (#34813).
            sk.rename_pattern_point(&old, &id);
        }
        Some(id)
    };
    Ok(Some(CornerKept { virtual_corner, moved, ..CornerKept::default() }))
}

/// Points at distances `da` along a and `db` along b from the corner; lines shortened to them.
fn cut_corner(
    sk: &mut Sketch,
    la: usize,
    lb: usize,
    c: usize,
    fa: usize,
    fb: usize,
    da: f64,
    db: f64,
    retain: bool,
    cmd: &str,
) -> Result<(usize, usize, Vec2, CornerKept)> {
    let (pc, pa, pb) = (sk.point(c).unwrap_or_default(), sk.point(fa).unwrap_or_default(), sk.point(fb).unwrap_or_default());
    if !(da > 1e-9 && db > 1e-9 && da < pc.dist(pa) - 1e-9 && db < pc.dist(pb) - 1e-9) {
        return Err(bad(cmd, "too large for these lines"));
    }
    let u = (pa - pc).normalized().ok_or_else(|| bad(cmd, "degenerate line"))?;
    let v = (pb - pc).normalized().ok_or_else(|| bad(cmd, "degenerate line"))?;
    let ta = sk.add_point(pc + u * da, None)?;
    let tb = sk.add_point(pc + v * db, None)?;
    let mut moved = keep_side_relations(sk, la)?;
    moved.extend(keep_side_relations(sk, lb)?);
    reattach(sk, la, c, ta);
    reattach(sk, lb, c, tb);
    let mut kept = keep_corner(sk, c, [(la, ta), (lb, tb)], retain)?;
    if let Some(k) = &mut kept {
        k.moved.extend(moved);
    }
    let removed = kept.is_none();
    if removed {
        sk.remove_points(&[c]);
    }
    // Indices shift when the corner point was removed.
    let fix = |i: usize| if removed && i > c { i - 1 } else { i };
    Ok((fix(ta), fix(tb), pc, kept.unwrap_or_default()))
}

/// A `points` entry: the two curves meeting at the corner (`a` and `b`) as given, or a point
/// reference to round.
fn corner_arg(q: &Value) -> Value {
    match q {
        Value::Object(o) if o.contains_key("a") || o.contains_key("b") || o.contains_key("point") => q.clone(),
        _ => json!({ "point": q }),
    }
}

/// The corners a fillet or chamfer works on: several at once (`points`), each like a single
/// `point`, or the one corner `point` or `a`, `b` name.
fn corner_list(p: &Value, cmd: &str) -> Result<Vec<Value>> {
    match p.get("points").and_then(Value::as_array) {
        Some(a) if !a.is_empty() && a.len() <= 500 => Ok(a.iter().map(corner_arg).collect()),
        Some(_) => Err(bad(cmd, "`points` must list 1…500 corners")),
        None => Ok(vec![p.clone()]),
    }
}

/// The point a corner entry names: the point `point` references, or the shared end of the two
/// lines `a` and `b` name.
fn corner_point(sk: &Sketch, q: &Value) -> Option<usize> {
    if let Some(r) = str_(q, "point") {
        return sk.resolve_point(r);
    }
    let ends = |id: Option<&str>| {
        id.and_then(|i| sk.curve_index(i)).and_then(|l| match sk.curves.get(l).map(|c| &c.kind) {
            Some(CurveKind::Line { a, b }) => Some((*a, *b)),
            _ => None,
        })
    };
    let (Some((a0, a1)), Some((b0, b1))) = (ends(str_(q, "a")), ends(str_(q, "b"))) else { return None };
    if a0 == b0 || a0 == b1 {
        Some(a0)
    } else if a1 == b0 || a1 == b1 {
        Some(a1)
    } else {
        None
    }
}

/// The corners symmetric to the one at point `p`, with the line each mirrors about: a Symmetry
/// constraint ties a point to its mirror image, so the corner tied to the one being rounded is
/// rounded with it (#18075).
fn symmetric_twins(sk: &Sketch, p: usize) -> Vec<(usize, usize)> {
    sk.constraints
        .iter()
        .filter_map(|k| match k.kind {
            ConstraintKind::Symmetric { p: a, q: b, l } if a == p && b != p => Some((b, l)),
            ConstraintKind::Symmetric { p: a, q: b, l } if b == p && a != p => Some((a, l)),
            _ => None,
        })
        .collect()
}

/// The two ordinary lines that meet at the corner `twin` symmetric to the corner at `corner`, in
/// the order that mirrors the sides `la` and `lb` of the corner they mirror: the side the mirror
/// of `la` runs along comes first. None when the counterpart is not a corner two ordinary lines
/// make.
fn twin_sides(sk: &Sketch, corner: usize, twin: usize, la: usize, lb: usize, axis: usize) -> Option<(String, String)> {
    let lines: Vec<usize> = (0..sk.curves.len())
        .filter(|i| {
            matches!(sk.curves.get(*i).map(|c| &c.kind), Some(CurveKind::Line { .. }))
                && sk.curves[*i].kind.uses(twin)
                && !sk.is_linked_curve(*i)
                && !sk.is_ellipse_axis(*i)
        })
        .collect();
    // A construction line ending there too (a diagonal that centres something) is not one of the
    // corner's sides, as in [`corner`].
    let sides: Vec<usize> = if lines.len() == 2 { lines } else { lines.into_iter().filter(|i| !sk.curves[*i].construction).collect() };
    let [a, b] = sides[..] else { return None };
    // The corners the command refuses when they are named: an infinite line has no corner, and an
    // offset's output follows its source rather than being cut.
    let ordinary = |l: usize| sk.curves.get(l).is_some_and(|c| !c.infinite && sk.offset_distance(&c.id).is_none());
    if !ordinary(a) || !ordinary(b) || sk.curves.iter().any(|c| c.infinite && c.kind.uses(twin)) {
        return None;
    }
    // The far end of a side: the one that is not the corner.
    let far = |l: usize, at: usize| -> Option<Vec2> {
        let CurveKind::Line { a, b } = sk.curves.get(l).map(|c| &c.kind)? else { return None };
        let other = if *a == at { *b } else { *a };
        sk.point(other)
    };
    // A point reflected about the symmetry line, as the Mirror tool reflects it.
    let mirrored = |p: Vec2| -> Option<Vec2> {
        let Shape::Line { a, b } = sk.shape(axis)? else { return None };
        let u = (b - a).normalized()?;
        let foot = a + u * (p - a).dot(u);
        Some(foot * 2.0 - p)
    };
    // The sides in the order that mirrors the corner's own: the side the mirror of `la` runs
    // along comes first, so a chamfer that measures different distances along its two sides keeps
    // them on the mirrored sides.
    let order = match (far(la, corner), far(lb, corner), far(a, twin), far(b, twin)) {
        (Some(pa), Some(pb), Some(fa), Some(fb)) => match mirrored(pa).zip(mirrored(pb)) {
            Some((ma, mb)) if ma.dist(fa) + mb.dist(fb) > ma.dist(fb) + mb.dist(fa) => (b, a),
            _ => (a, b),
        },
        _ => (a, b),
    };
    let (first, second) = order;
    Some((sk.curves.get(first)?.id.clone(), sk.curves.get(second)?.id.clone()))
}

/// Two whole circles given as a corner's `a` and `b` (#2379) are cut where they cross, as two
/// lines that run past each other are: each loses its shorter piece between the two crossings
/// (the one inside the other circle when both pieces are as long). Both crossings are then
/// corners of the two arcs left, rounded alike. For circles of about one size that is their
/// joint outline with both waists rounded; a small circle that lies mostly inside a large one
/// keeps its inner piece instead, so the large circle comes out notched by the small one. Circles that don't cross or only touch have no
/// corner; another curve crossing a piece that would go is refused, as the cut would leave
/// pieces of it. A projected circle is refused until Break Link, as Trim refuses it.
fn cut_crossing_circles(sk: &mut Sketch, corners: Vec<Value>, cmd: &str) -> Result<Vec<Value>> {
    let mut out = Vec::with_capacity(corners.len());
    for q in corners {
        let circle = |k: &str| {
            str_(&q, k).and_then(|i| sk.curve_index(i)).filter(|c| sk.curves.get(*c).is_some_and(|c| matches!(c.kind, CurveKind::Circle { .. })))
        };
        let (None, Some(a), Some(b)) = (str_(&q, "point"), circle("a"), circle("b")) else {
            out.push(q);
            continue;
        };
        let (Some(sa), Some(sb)) = (sk.shape(a), sk.shape(b)) else {
            out.push(q);
            continue;
        };
        let (Shape::Round { c: ca, r: ra, .. }, Shape::Round { c: cb, r: rb, .. }) = (sa, sb) else {
            out.push(q);
            continue;
        };
        if a == b {
            out.push(q);
            continue;
        }
        if let Some(c) = [a, b].into_iter().find(|c| sk.is_linked_curve(*c)) {
            let id = sk.curves.get(c).map(|c| c.id.clone()).unwrap_or_default();
            return Err(bad(cmd, format!("`{id}` is projected from the model — use Break Link on it, then Fillet again")));
        }
        let tol = TOL * 10.0 * (1.0 + ra.max(rb));
        let [x0, x1] = intersections(&sa, &sb)[..] else {
            return Err(bad(cmd, "the circles don't cross: there is no corner to round"));
        };
        if x0.dist(x1) <= tol {
            return Err(bad(cmd, "the circles only touch: there is no corner to round"));
        }
        for (c, centre, r, other) in [(a, ca, ra, cb), (b, cb, rb, ca)] {
            let Some(pick) = planar::shorter_piece_middle(centre.into(), r, other.into(), x0.into()).map(Vec2::from) else {
                return Err(bad(cmd, "the circles don't cross: there is no corner to round"));
            };
            let shape = sk.shape(c).ok_or_else(|| bad(cmd, "curve"))?;
            let (cuts, _) = trim_cuts(sk, c, cmd)?.around(shape.param(shape.project(pick)));
            if cuts.len() != 2 || !cuts.iter().all(|k| k.position.dist(x0) <= tol || k.position.dist(x1) <= tol) {
                let id = sk.curves.get(c).map(|c| c.id.clone()).unwrap_or_default();
                return Err(bad(cmd, format!("another curve crosses the piece of `{id}` the fillet would cut off: trim the circles first")));
            }
            remove_piece(sk, c, pick, cmd)?;
        }
        // One corner at each crossing.
        out.push(q.clone());
        out.push(q);
    }
    Ok(out)
}

/// The corners a fillet or chamfer works on, and the corners symmetric to them: a corner tied to
/// another by a Symmetry constraint is cut with its counterpart, so the mirrored part of a sketch
/// keeps the shape the other side has (#18075). The Mirror tool ties every copied point to its
/// source that way, and a Symmetry constraint between two corners of one outline says the same.
/// A counterpart that is not a corner two ordinary lines make is left alone, so a command that
/// worked on its own still works.
fn symmetric_corners(sk: &Sketch, corners: &[Value], cmd: &str) -> Vec<Value> {
    let mut out = corners.to_vec();
    let mut named: std::collections::BTreeSet<usize> = corners.iter().filter_map(|q| corner_point(sk, q)).collect();
    // Newly found corners may themselves have mirrored copies.
    let mut next = 0;
    while let Some(q) = out.get(next).cloned() {
        next += 1;
        let Some(c) = corner_point(sk, &q) else { continue };
        let Ok((la, lb, _, _, _)) = corner(sk, &q, cmd) else { continue };
        for (twin, axis) in symmetric_twins(sk, c) {
            if named.contains(&twin) {
                continue;
            }
            let Some((a, b)) = twin_sides(sk, c, twin, la, lb, axis) else { continue };
            named.insert(twin);
            out.push(json!({ "a": a, "b": b }));
        }
    }
    out
}

fn fillet(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.fillet";
    let r_expr = req_expr(cmd, p, "radius")?;
    let corners = corner_list(p, cmd)?;
    let curvature = SketchFilletType::read(p).map_err(|e| bad(cmd, e))? == Some(SketchFilletType::Curvature);
    let on_sheet = s.sheet_sketching();
    let lead_in = fillet_edit::reach_asked(&s.doc, p, curvature, on_sheet, cmd)?;
    // For two parallel lines: which end of line `a` the half circle joins.
    let far_end = match str_(p, "end") {
        None | Some("start") => false,
        Some("end") => true,
        Some(_) => return Err(bad(cmd, "`end` must be \"start\" or \"end\"")),
    };
    // Corners of two drawn 3D lines are rounded with 3D arcs (#21319).
    if let Some(rounded) = super::sketch_3d::fillet_3d(s, p, cmd, &r_expr, &corners, curvature)? {
        return reply(cmd, rounded);
    }
    // The design sketch edited, whose features' offset-boundary profiles a released offset freezes.
    let design_sketch = if on_sheet { None } else { Some(sketch_store::target(s, p, cmd)?) };
    // The values the edit's own solve takes, for the trials of `release_holds_that_block`.
    let live_driven = measured_now(s);
    let (out, info) = edit(s, p, cmd, false, |sk, doc| {
        let stored = sk.driving_values();
        // Only the first corner's curves can be looked up before anything is cut: a later one may
        // name the construction line an earlier one leaves (#35963).
        for (i, q) in corners.iter().enumerate() {
            if i == 0 {
                check_corner_curves(sk, q, cmd)?;
            }
            refuse_group_corner(sk, q, cmd)?;
        }
        let r =
            super::sketch::drawn_value(doc, &r_expr, solidcraft_doc::expr::Kind::Length, on_sheet).map_err(|e| bad(cmd, format!("radius: {e}")))?;
        if !(r > 1e-9 && r < 1e8) {
            return Err(bad(cmd, "radius must be positive"));
        }
        let drawn = drawn_ids(sk);
        // Two parallel lines are joined by a half circle, whose radius their spacing fixes (#16238).
        if let [q] = &corners[..]
            && !curvature
            && let Some((la, lb)) = parallel_pair(sk, q, cmd)?
        {
            let (arc, cons) = fillet_semicircle(sk, la, lb, far_end, cmd)?;
            let arc_id = sk.curves.get(arc).map(|c| c.id.clone()).unwrap_or_default();
            follow_corners(doc, design_sketch, &drawn, sk, std::slice::from_ref(&arc_id));
            return Ok((vec![arc_id], cons, String::new(), kept_json(Vec::new()), Vec::new(), UsedUp::default(), Vec::new()));
        }
        // A corner symmetric to another is rounded with it (#18075).
        let corners = symmetric_corners(sk, &corners, cmd);
        let mut freed = Vec::new();
        for q in &corners {
            refuse_group_corner(sk, q, cmd)?;
            freed.extend(break_linked_sides(sk, q, cmd)?);
        }
        let released = release_corner_offsets(sk, doc, live_driven.as_ref(), design_sketch, &corners, cmd)?;
        let corners = cut_crossing_circles(sk, corners, cmd)?;
        let pname = if on_sheet { r_expr.to_string() } else { doc.new_model_param(&r_expr, &super::sketch::drawn_unit(doc, &r_expr))? };
        // The arcs by id: a fillet that takes a whole line removes it, which renumbers the curves.
        let (mut arcs, mut cons, mut kept): (Vec<String>, Vec<String>, _) = (Vec::new(), Vec::new(), Vec::new());
        // The constraints the sketch had: those the corners add among themselves are not the user's.
        let held: std::collections::BTreeSet<String> = sk.constraints.iter().map(|c| c.id.clone()).collect();
        for q in &corners {
            let entry_far_end = match str_(q, "end") {
                Some("end") => true,
                Some("start") => false,
                _ => far_end,
            };
            check_corner_curves(sk, q, cmd)?;
            // What this corner uses up, apart from what the other corners do.
            let drawn = drawn_ids(sk);
            let (arc, mut c, k) = fillet_corner(doc, sk, q, r, lead_in, entry_far_end, cmd)?;
            kept.push(k);
            // One radius for them all: the first carries the dimension, the rest are equal to it.
            match arcs.first().and_then(|first| sk.curve_index(first)) {
                None => c.push(sk.add_constraint(ConstraintKind::Radius { c: arc, value: r }, Some(pname.clone()))?),
                Some(first) => c.push(add_c(sk, ConstraintKind::Equal { a: first, b: arc })?),
            }
            cons.extend(c);
            let arc_id = sk.curves.get(arc).map(|c| c.id.clone()).unwrap_or_default();
            follow_corners(doc, design_sketch, &drawn, sk, std::slice::from_ref(&arc_id));
            arcs.push(arc_id);
        }
        release_holds_that_block(doc, live_driven.as_ref(), &stored, sk, &mut kept);
        // A later corner that uses up a line takes the tangency an earlier one put on it.
        cons.retain(|id| sk.constraints.iter().any(|c| c.id == *id));
        let used_up = UsedUp::of(&mut kept, &held);
        Ok((arcs, cons, pname, kept_json(kept), released, used_up, freed))
    })?;
    let (curves, constraints, param, (virtual_corners, moved_to_virtual_corner), offset_released, used_up, freed) = out;
    let warning = [used_up.warning(), freed_warning(&freed)].into_iter().flatten().collect::<Vec<_>>();
    reply(
        cmd,
        FilletResult {
            curves,
            constraints,
            expression: (on_sheet && !param.is_empty()).then_some(r_expr.to_string()),
            param: (!on_sheet && !param.is_empty()).then_some(param),
            virtual_corners,
            moved_to_virtual_corner,
            offset_released,
            warning: (!warning.is_empty()).then(|| warning.join("; ")),
            used_up_lines: used_up.lines,
            released: used_up.released,
            sketch: info,
            created: None,
            param_warnings: Vec::new(),
        },
    )
}

/// What a fillet's reply says of the lines its radius used up (#35963).
#[derive(Default)]
struct UsedUp {
    lines: Vec<UsedUpLine>,
    released: Vec<Value>,
}

impl UsedUp {
    /// Taken from every corner's outcome. Of the constraints that went with the lines, only those
    /// in `held` (in the sketch before the fillet) are named. A construction line one corner left
    /// and a later one used up is not a line of the user's: the entry it stood in for takes what
    /// the later corner left in its place.
    fn of(kept: &mut [CornerKept], held: &std::collections::BTreeSet<String>) -> Self {
        let mut out = Self::default();
        for k in kept {
            for used in k.used_up.drain(..) {
                match out.lines.iter_mut().find(|l| l.construction.as_ref() == Some(&used.line)) {
                    Some(earlier) => earlier.construction = used.construction,
                    None => out.lines.push(used),
                }
            }
            out.released.extend(k.dropped.drain(..).filter(|(id, _)| held.contains(id)).map(|(id, kind)| json!({"id": id, "kind": kind})));
        }
        out
    }

    fn warning(&self) -> Option<String> {
        let names = self.lines.iter().map(|l| format!("`{}`", l.line)).collect::<Vec<_>>().join(", ");
        match self.lines.len() {
            0 => None,
            1 => {
                Some(format!("the radius needs the whole length of {names}, so that line was removed; a smaller radius later does not bring it back"))
            }
            _ => Some(format!(
                "the radius needs the whole length of {names}, so those lines were removed; a smaller radius later does not bring them back"
            )),
        }
    }
}

/// The two lines of a corner given as `{a, b}` when they are parallel, share no end and lie
/// apart: a pair a half circle joins (#16238). None for anything else, so lines lying on each
/// other and every other corner go the ordinary way (and are refused there as before).
fn parallel_pair(sk: &Sketch, p: &Value, cmd: &str) -> Result<Option<(usize, usize)>> {
    if str_(p, "point").is_some() {
        return Ok(None);
    }
    let (Some(la), Some(lb)) = (str_(p, "a").and_then(|i| sk.curve_index(i)), str_(p, "b").and_then(|i| sk.curve_index(i))) else {
        return Ok(None);
    };
    let ends = |l: usize| match sk.curves.get(l).map(|c| &c.kind) {
        Some(CurveKind::Line { a, b }) => Some((*a, *b)),
        _ => None,
    };
    let (Some((a0, a1)), Some((b0, b1))) = (ends(la), ends(lb)) else { return Ok(None) };
    if la == lb || [a0, a1].iter().any(|x| *x == b0 || *x == b1) {
        return Ok(None);
    }
    let (Some(p0), Some(p1), Some(q0), Some(q1)) = (sk.point(a0), sk.point(a1), sk.point(b0), sk.point(b1)) else { return Ok(None) };
    let (da, db) = (p1 - p0, q1 - q0);
    if da.len() <= TOL || db.len() <= TOL || da.cross(db).abs() > 1e-9 * da.len() * db.len() {
        return Ok(None);
    }
    // Lying on one line: no corner, no half circle.
    if (q0 - p0).cross(da).abs() / da.len() <= TOL * 10.0 {
        return Ok(None);
    }
    for l in [la, lb] {
        let plain = sk.curves.get(l).is_some_and(|c| !c.infinite && sk.offset_distance(&c.id).is_none());
        if sk.is_ellipse_axis(l) || sk.is_linked_curve(l) || !plain {
            return Err(bad(cmd, "a half circle cannot join an infinite line, an offset's line, or a linked or axis line"));
        }
    }
    Ok(Some((la, lb)))
}

/// Join two parallel lines with a half circle tangent to both: its diameter is their spacing,
/// its centre is on the mid-line between them, and it bulges away from the lines at their `start`
/// (`far` false: the end at the lower side along line `a`'s direction) or `end` side. Both lines
/// are cut back to where the half circle meets them: the inner of the two ends on that side, so
/// the longer line loses its overhang. Returns the arc and its tangent constraints (#16238).
fn fillet_semicircle(sk: &mut Sketch, la: usize, lb: usize, far: bool, cmd: &str) -> Result<(usize, Vec<String>)> {
    let ends = |l: usize| match sk.curves.get(l).map(|c| &c.kind) {
        Some(CurveKind::Line { a, b }) => Some((*a, *b)),
        _ => None,
    };
    let (Some((a0, a1)), Some((b0, b1))) = (ends(la), ends(lb)) else { return Err(bad(cmd, "a half circle joins two lines")) };
    let (Some(p0), Some(p1), Some(q0), Some(q1)) = (sk.point(a0), sk.point(a1), sk.point(b0), sk.point(b1)) else {
        return Err(bad(cmd, "a line's end is missing"));
    };
    let u = (p1 - p0).normalized().ok_or_else(|| bad(cmd, "degenerate line"))?;
    let spacing = (q0 - p0).cross(u).abs();
    if spacing <= TOL * 10.0 {
        return Err(bad(cmd, "the lines lie on each other: there is no gap for a half circle"));
    }
    // Positions along `u`, from line a's first end.
    let (ta0, ta1) = (0.0, (p1 - p0).dot(u));
    let (tb0, tb1) = ((q0 - p0).dot(u), (q1 - p0).dot(u));
    // Each line's end at the low and at the high side, with its position.
    let (low_a, high_a) = if ta0 <= ta1 { ((a0, ta0), (a1, ta1)) } else { ((a1, ta1), (a0, ta0)) };
    let (low_b, high_b) = if tb0 <= tb1 { ((b0, tb0), (b1, tb1)) } else { ((b1, tb1), (b0, tb0)) };
    let (lo, hi) = (low_a.1.max(low_b.1), high_a.1.min(high_b.1));
    if hi - lo <= TOL * 10.0 {
        return Err(bad(cmd, "the lines do not overlap, so there is no end of both for a half circle to join"));
    }
    let x = if far { hi } else { lo };
    let (end_a, end_b) = if far { (high_a.0, high_b.0) } else { (low_a.0, low_b.0) };
    let (pa, pb) = (p0 + u * x, q0 + u * (x - tb0));
    // A line whose end moves must not be held by anything that moving would break.
    for (l, e, to) in [(la, end_a, pa), (lb, end_b, pb)] {
        if sk.point(e).is_some_and(|q| q.dist(to) <= TOL * 10.0) {
            continue;
        }
        let id = sk.curves.get(l).map(|c| c.id.clone()).unwrap_or_default();
        let other_curve = sk.curves.iter().enumerate().any(|(i, c)| i != l && c.kind.uses(e));
        let positioned = sk.points.get(e).is_some_and(|q| q.fixed || q.exprs.is_some() || q.link.is_some());
        let sized = sk.constraints.iter().any(|k| matches!(k.kind, ConstraintKind::Length { l: y, .. } if y == l) || side_relation(&k.kind, l));
        if e == 0 || other_curve || positioned || sized || sk.constraints.iter().any(|k| k.kind.refers_to_point(e)) {
            return Err(bad(cmd, format!("`{id}` must be cut back to the half circle, and its end or its length is held by other geometry")));
        }
    }
    for (e, to) in [(end_a, pa), (end_b, pb)] {
        if let Some(q) = sk.points.get_mut(e) {
            q.pos = to;
        }
    }
    let center = (pa + pb) * 0.5;
    // The half circle bulges to the low side for `start`, the high side for `end`; run
    // counter-clockwise from the end whose offset from the centre is the turn of the bulge.
    let w = if far { u } else { u * -1.0 };
    let n = Vec2::new(w.y, -w.x);
    let (first, second, p_first) = if (pa - center).dot(n) > 0.0 { (end_a, end_b, pa) } else { (end_b, end_a, pb) };
    let arc = sk.add_arc(center, p_first, center * 2.0 - p_first, [None, Some(first), Some(second)], None)?;
    keep_guide_corner(sk, arc, [la, lb]);
    let cons = vec![add_c(sk, ConstraintKind::Tangent { a: la, b: arc })?, add_c(sk, ConstraintKind::Tangent { a: lb, b: arc })?];
    Ok((arc, cons))
}

/// The virtual corners kept and the constraints moved to them, for a response.
fn kept_json(kept: Vec<CornerKept>) -> (Vec<String>, Vec<String>) {
    let vcs = kept.iter().filter_map(|k| k.virtual_corner.clone()).collect();
    let mut moved: Vec<String> = Vec::new();
    for id in kept.into_iter().flat_map(|k| k.moved) {
        if !moved.contains(&id) {
            moved.push(id);
        }
    }
    (vcs, moved)
}

/// A length of `v` mm for a refusal, in the design's own length unit: `25.4` reads `1 in` in an inch design. A
/// millimetre design keeps the text `as_mm` gives.
pub(super) fn length_shown(doc: &solidcraft_doc::Document, v: f64, as_mm: impl FnOnce() -> String) -> String {
    match doc.design_length(v) {
        (unit, text) if unit != "mm" => text,
        _ => as_mm(),
    }
}

/// Whole millimetres print without a decimal (`40 mm`); any other value drops trailing zeros.
pub(super) fn plain_millimetres(v: f64) -> String {
    let whole = v.round();
    if whole.is_finite() && whole.abs() < 1e15 && (v - whole).abs() <= 1e-6 {
        return format!("{}", whole as i64);
    }
    let mut text = format!("{v:.6}");
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    text
}

/// Move a constraint that sets `from`'s direction, or holds a point on it, onto `to`, a line on the
/// same end points in the same order: a point keeps its place, and its share of the length. True
/// when it holds a point.
fn retarget_line_hold(kind: &mut ConstraintKind, from: usize, to: usize) -> bool {
    match kind {
        ConstraintKind::PointOnCurve { c, .. } | ConstraintKind::PointAlong { c, .. } if *c == from => {
            *c = to;
            return true;
        }
        ConstraintKind::Horizontal { l } | ConstraintKind::Vertical { l } | ConstraintKind::LineAngle { l, .. } if *l == from => *l = to,
        ConstraintKind::Parallel { a, b }
        | ConstraintKind::Perpendicular { a, b }
        | ConstraintKind::Collinear { a, b }
        | ConstraintKind::Angle { a, b, .. }
            if *a == from || *b == from =>
        {
            if *a == from {
                *a = to;
            }
            if *b == from {
                *b = to;
            }
        }
        _ => {}
    }
    false
}

/// Let go of the points held on construction lines where holding them would stop the sketch from
/// solving or put its geometry elsewhere, like the used-up line's other constraints. A radius may
/// miss the line's length by the join tolerance, and the corner moves by as much: fixed points can
/// leave it no room to. And an offset of a side the fillet cut is cut back with it, which takes
/// along an end of it that was held on the line. The trials solve as the edit itself will: with the
/// offsets refreshed, from the values the sketch was solved for (`stored`), for the ones the model
/// has now (`live_driven`: what its driven dimensions measure, `None` on a sheet).
fn release_holds_that_block(
    doc: &solidcraft_doc::Document,
    live_driven: Option<&std::collections::BTreeMap<String, solidcraft_doc::expr::Value>>,
    stored: &solidcraft_sketch::DrivingValues,
    sk: &mut Sketch,
    kept: &mut [CornerKept],
) {
    use solidcraft_doc::expr::Value as Amount;
    type Places = std::collections::BTreeMap<String, Vec2>;
    let carried: std::collections::BTreeMap<String, &'static str> = kept.iter_mut().flat_map(|k| k.carried.drain(..)).collect();
    if !sk.constraints.iter().any(|c| carried.contains_key(&c.id)) {
        return;
    }
    // A sheet's dimensions hold expressions of their own, already worked out in the sketch.
    let (mut values, _) = doc.param_values_with(live_driven);
    for c in &sk.constraints {
        if let (Some(name), Some(value)) = (&c.param, c.kind.value()) {
            values.entry(name.clone()).or_insert(if c.kind.is_angle() { Amount::angle(value) } else { Amount::length(value) });
        }
    }
    let places = |sk: &Sketch| -> Places { sk.points.iter().map(|p| (p.id.clone(), p.pos)).collect() };
    let solved = |mut trial: Sketch| -> Option<Places> {
        trial.detach_offset_points().ok()?;
        trial.refresh_offsets().ok()?;
        let report = doc.solve_sketch_with_analysis(&values, &mut trial, stored, None, solidcraft_sketch::Analysis::StatusOnly).ok()?;
        report.keeps_orientation().then(|| places(&trial))
    };
    // Room for the corner's own move, a join tolerance at most, to be shared out differently.
    let same = |a: &Places, b: &Places| a.iter().all(|(id, p)| b.get(id).is_none_or(|q| p.dist(*q) <= 10.0 * solidcraft_sketch::ENDPOINT_JOIN_TOL));
    let with = solved(sk.clone());
    if with.as_ref().is_some_and(|with| same(with, &places(sk))) {
        return;
    }
    let mut without = sk.clone();
    without.constraints.retain(|c| !carried.contains_key(&c.id));
    let Some(free) = solved(without.clone()) else { return };
    if with.is_some_and(|with| same(&with, &free)) {
        return;
    }
    if let Some(last) = kept.last_mut() {
        last.dropped.extend(sk.constraints.iter().filter_map(|c| carried.get(&c.id).map(|kind| (c.id.clone(), *kind))));
        *sk = without;
    }
}

/// Construction copy of `line` on its own points, so a fillet arc can stay tangent to that
/// direction after the stub is deleted. Constraints that set the line's direction or hold a point on
/// it move onto the copy; those holding a point are returned (id, kind). The copy stays in the
/// sketch: without it the arc is tangent only to the perpendicular side at its far end, which the
/// solver satisfies equally well by the outside three-quarter arc.
fn spent_line_support(sk: &mut Sketch, line: usize, cmd: &str) -> Result<(usize, Vec<(String, &'static str)>)> {
    let Some(CurveKind::Line { a, b }) = sk.curves.get(line).map(|c| c.kind.clone()) else {
        return Err(bad(cmd, "degenerate line"));
    };
    let support = sk.add_line_pts(a, b, None)?;
    if let Some(c) = sk.curves.get_mut(support) {
        c.construction = true;
    }
    let mut carried = Vec::new();
    for k in &mut sk.constraints {
        if retarget_line_hold(&mut k.kind, line, support) {
            carried.push((k.id.clone(), k.kind.name()));
        }
    }
    Ok((support, carried))
}

/// Open a closed side at the chosen crossing, retaining its id and centre.
/// Separate end points let the rounder move just the end at the corner.
fn open_circle_corner(sk: &mut Sketch, p: &Value, far_end: bool, cmd: &str) -> Result<Option<(usize, bool)>> {
    let (Some(a), Some(b)) = (str_(p, "a").and_then(|id| sk.curve_index(id)), str_(p, "b").and_then(|id| sk.curve_index(id))) else {
        return Ok(None);
    };
    let pair = [(a, b), (b, a)].into_iter().find(|(c, other)| {
        sk.curves.get(*c).is_some_and(|cv| matches!(cv.kind, CurveKind::Circle { .. })) && editable_line_or_arc(sk, *other).is_some()
    });
    let Some((circle, other)) = pair else { return Ok(None) };
    if sk.is_linked_curve(circle) {
        return Err(bad(cmd, "the circle is projected: use Break Link before Fillet"));
    }
    let (Some(sa), Some(sb)) = (sk.shape(circle), sk.shape(other)) else { return Ok(None) };
    if matches!(sk.curves.get(other).map(|cv| &cv.kind), Some(CurveKind::Arc { .. })) {
        return Err(bad(cmd, "not supported yet: filleting a circle and an arc; trim the circle first"));
    }
    if let Shape::Round { c, r, .. } = sa
        && (sb.project(c).dist(c) - r).abs() <= TOL * 10.0
    {
        return Err(bad(cmd, "the line is tangent to the circle: there is no corner to round"));
    }
    // The intersection routine uses supporting circles and infinite lines.
    // Only crossings on both selected curves can become this corner.
    let hits: Vec<_> = intersections_within(&sa, &sb, TOL * 10.0)
        .into_iter()
        .filter(|hit| on_bounded(&sa, *hit).is_some() && on_bounded(&sb, *hit).is_some())
        .collect();
    let hit = if far_end { hits.last() } else { hits.first() };
    let Some(hit) = hit.copied() else {
        return Err(bad(cmd, "the circle and the other curve do not meet: there is no corner to round"));
    };
    let Some(CurveKind::Circle { c, .. }) = sk.curves.get(circle).map(|cv| cv.kind.clone()) else { return Ok(None) };
    let ccw = p.get("at").and_then(vec2).is_none_or(|pick| (sa.param(sa.project(pick)) - sa.param(hit)).rem_euclid(TAU) <= PI);
    let start = sk.add_point(hit, None)?;
    let end = sk.add_point(hit, None)?;
    sk.release_pattern_radius(circle);
    if let Some(cv) = sk.curves.get_mut(circle) {
        cv.kind = CurveKind::Arc { c, a: start, b: end };
    }
    Ok(Some((circle, ccw)))
}

/// The first side of a corner (`point` or `a`, `b`) that is not a straight line.
fn curved_side(sk: &Sketch, p: &Value) -> Option<String> {
    let sides = match str_(p, "point") {
        Some(r) => corner_sides(sk, sk.resolve_point(r)?),
        None => ["a", "b"].iter().filter_map(|k| sk.curve_index(str_(p, k)?)).collect(),
    };
    sides.into_iter().filter_map(|i| sk.curves.get(i)).find(|c| !matches!(c.kind, CurveKind::Line { .. })).map(|c| c.id.clone())
}

/// Round the corner `c` of lines `la` and `lb`, whose far ends are `fa` and `fb` and which open by
/// twice `half`, with the lead-in round of radius `r` that starts `reach` times as far out as an arc:
/// the round, the constraints that hold its corner on both lines and what became of the corner
/// point, which it keeps.
fn lead_in_corner(
    doc: &solidcraft_doc::Document,
    sk: &mut Sketch,
    [la, lb, c, fa, fb]: [usize; 5],
    [r, reach]: [f64; 2],
    half: f64,
    cmd: &str,
) -> Result<(usize, Vec<String>, CornerKept)> {
    let shape = cad_geom::lead_in::LeadIn::opening(half, reach).ok_or_else(|| bad(cmd, "the lines are parallel"))?;
    let at = |i: usize| sk.point(i).unwrap_or_default();
    let start = shape.start(r);
    let room = at(fa).dist(at(c)).min(at(fb).dist(at(c)));
    // It ends in a line on both sides: nothing of a line it needs whole is left to end in.
    if start + solidcraft_sketch::ENDPOINT_JOIN_TOL >= room {
        let largest = shape.radius(room);
        let shorter =
            fillet_edit::lead_in_that_fits(reach, start, room).map(|lead_in| format!(", or `lead_in` {lead_in} or less")).unwrap_or_default();
        return Err(bad(
            cmd,
            format!(
                "the radius is too large for a curvature-continuous round of that corner (it needs {} of each line and has to leave a part of both; the radius must be below {}{shorter})",
                length_shown(doc, start, || format!("{start:.3} mm")),
                length_shown(doc, largest, || format!("{} mm", plain_millimetres(largest)))
            ),
        ));
    }
    let (ta, tb, _, kept) = cut_corner(sk, la, lb, c, fa, fb, start, start, true, cmd)?;
    let round = sk.add_lead_in(c, ta, tb, reach)?;
    keep_guide_corner(sk, round, [la, lb]);
    let holds = |k: &ConstraintKind| matches!(k, ConstraintKind::PointOnCurve { p, c: on } if *p == c && (*on == la || *on == lb));
    let cons = sk.constraints.iter().filter(|k| holds(&k.kind)).map(|k| k.id.clone()).collect();
    Ok((round, cons, kept))
}

/// Round one corner (`point` or `a`, `b`) with an arc of radius `r` tangent to both curves, or
/// with the round of that radius whose lead-in reaches `lead_in` (between two lines only): the round, the
/// constraints that hold it and what became of the corner point.
fn fillet_corner(
    doc: &solidcraft_doc::Document,
    sk: &mut Sketch,
    p: &Value,
    r: f64,
    lead_in: Option<f64>,
    far_end: bool,
    cmd: &str,
) -> Result<(usize, Vec<String>, CornerKept)> {
    // Nested so this direction test stays on `fillet_corner`'s existing geometry site.
    fn end_direction(sk: &Sketch, curve: usize, at: usize) -> Option<Vec2> {
        match sk.curves.get(curve)?.kind {
            CurveKind::Line { a, b } => (sk.point(b)? - sk.point(a)?).normalized(),
            CurveKind::Arc { c, .. } | CurveKind::Circle { c, .. } => (sk.point(at)? - sk.point(c)?).perp().normalized(),
            CurveKind::Conic { a, b, apex, .. } => {
                let d = if at == a {
                    sk.point(apex)? - sk.point(a)?
                } else if at == b {
                    sk.point(b)? - sk.point(apex)?
                } else {
                    return None;
                };
                d.normalized()
            }
            _ => None,
        }
    }
    // A curve that already ends at `far` tangent to `line`: not a construction one, unless it is
    // the round of a construction side.
    fn tangent_continuation(sk: &Sketch, line: usize, far: usize) -> Option<usize> {
        let dir = end_direction(sk, line, far)?;
        (0..sk.curves.len()).find(|&i| {
            if i == line {
                return false;
            }
            let Some(cu) = sk.curves.get(i) else { return false };
            if cu.construction && !(matches!(cu.kind, CurveKind::Arc { .. }) && guide_curve(sk, line)) {
                return false;
            }
            let Some((a, b)) = cu.kind.ends() else { return false };
            if a != far && b != far {
                return false;
            }
            end_direction(sk, i, far).is_some_and(|t| dir.cross(t).abs() <= solidcraft_sketch::TANGENT_ANGLE_TOL)
        })
    }
    refuse_spatial_corner(sk, p, cmd)?;
    refuse_infinite_corner(sk, p, cmd)?;
    refuse_offset_corner(sk, p, cmd)?;
    let opened = open_circle_corner(sk, p, far_end, cmd)?;
    weld_corner(sk, p);
    let mut split_moved = Vec::new();
    let resolved = meet_touching_or_crossing(sk, p, far_end, cmd)?.map(|(a, b, moved)| {
        split_moved = moved;
        json!({ "a": a, "b": b })
    });
    let p = resolved.as_ref().unwrap_or(p);
    // Either end can be attached by the meeting step. Anticlockwise picks
    // need the shared corner at the start; clockwise picks need it at the end.
    if let Some((circle, ccw)) = opened {
        let other_ends = ["a", "b"]
            .into_iter()
            .filter_map(|key| str_(p, key).and_then(|id| sk.curve_index(id)))
            .find(|&ci| ci != circle)
            .and_then(|ci| sk.curves.get(ci)?.kind.ends());
        if let Some((u, v)) = other_ends
            && let Some(cv) = sk.curves.get_mut(circle)
            && let CurveKind::Arc { a, b, .. } = &mut cv.kind
        {
            let start_shared = *a == u || *a == v;
            let end_shared = *b == u || *b == v;
            if (ccw && end_shared) || (!ccw && start_shared) {
                std::mem::swap(a, b);
            }
        }
    }
    meet_lines(sk, p, cmd)?;
    let (la, lb, c, fa, fb) = match corner(sk, p, cmd) {
        Ok(x) => x,
        Err(e) if lead_in.is_some() => {
            return Err(curved_side(sk, p).map_or(e, |side| {
                bad(cmd, format!("not supported yet: `{side}` is not a straight line, and a curvature-continuous round needs two; use `type` constant, or a Blend Curve (sketch.blend_curve) with `continuity` g2"))
            }));
        }
        // Not two lines: a corner with a conic or a control point spline (#9178), or with an arc.
        // The free-form corner goes first: it leaves out construction curves that end there too.
        Err(e) => {
            if let Some((arc, cons)) = super::sketch_corner_freeform::round_freeform_corner(sk, p, r, cmd)? {
                return Ok((arc, cons, CornerKept { moved: split_moved, ..CornerKept::default() }));
            }
            let (arc, cons, mut kept) = round_corner(sk, p, r, opened.map(|(circle, _)| circle), cmd)?.ok_or(e)?;
            kept.moved.extend(split_moved);
            return Ok((arc, cons, kept));
        }
    };
    if [la, lb].into_iter().any(|line| sk.is_control_polygon_segment(line)) {
        return Err(bad(cmd, "control polygon sides cannot be filleted"));
    }
    // A spline's tangent handle is a construction line from a fit point, never a side. Where one
    // ends at the corner, the spline has handles (#9178).
    if let Some(spline) = [la, lb].into_iter().find_map(|l| sk.curves.get(l).and_then(|c| c.spline_handle_of.as_deref())) {
        return Err(bad(cmd, format!("`{spline}` has tangent handles: reset them first (sketch.spline.reset_handles)")));
    }
    let (pc, pa, pb) = (sk.point(c).unwrap_or_default(), sk.point(fa).unwrap_or_default(), sk.point(fb).unwrap_or_default());
    let u = (pa - pc).normalized().ok_or_else(|| bad(cmd, "degenerate line"))?;
    let v = (pb - pc).normalized().ok_or_else(|| bad(cmd, "degenerate line"))?;
    let half = 0.5 * u.cross(v).det_atan2(u.dot(v)).abs();
    if !(1e-6..=std::f64::consts::FRAC_PI_2 - 1e-9).contains(&half) {
        return Err(bad(cmd, "the lines are parallel"));
    }
    if let Some(reach) = lead_in {
        let (round, cons, mut kept) = lead_in_corner(doc, sk, [la, lb, c, fa, fb], [r, reach], half, cmd)?;
        kept.moved.extend(split_moved);
        return Ok((round, cons, kept));
    }
    let d = r / half.det_tan();
    let (len_a, len_b) = (pa.dist(pc), pb.dist(pc));
    // The tangent point lands on a line's far end within the sketch's own end-join tolerance:
    // that line leaves the profile. Any further and the radius does not fit.
    let tol = solidcraft_sketch::ENDPOINT_JOIN_TOL;
    if d > len_a + tol || d > len_b + tol {
        let largest = len_a.min(len_b) * half.det_tan();
        return Err(bad(
            cmd,
            format!(
                "the radius is too large for that corner (it needs {} of each line; the largest radius is {})",
                length_shown(doc, d, || format!("{d:.3} mm")),
                length_shown(doc, largest, || format!("{} mm", plain_millimetres(largest)))
            ),
        ));
    }
    let (spent_a, spent_b) = (d + tol >= len_a, d + tol >= len_b);
    // A spent line is cut just short of its far end, and the stub is removed below.
    let short = |len: f64| len - (len * 1e-6).max(1e-6);
    let far_ids = [fa, fb].map(|i| sk.points.get(i).map(|p| p.id.clone()).unwrap_or_default());
    // The arc stays tangent to a spent line's direction. A curve already tangent at the far end
    // (the other fillet of that side) takes the tangency; a corner there does not, or the solve
    // walks out to the exterior arc.
    let mut follows: [Option<String>; 2] = [None, None];
    let mut supports: [Option<String>; 2] = [None, None];
    let mut carried = Vec::new();
    for (i, (line, far, spent)) in [(la, fa, spent_a), (lb, fb, spent_b)].into_iter().enumerate() {
        if !spent {
            continue;
        }
        if let Some(next) = tangent_continuation(sk, line, far) {
            follows[i] = sk.curves.get(next).map(|c| c.id.clone());
        } else {
            let (copy, held) = spent_line_support(sk, line, cmd)?;
            carried.extend(held);
            supports[i] = sk.curves.get(copy).map(|c| c.id.clone());
        }
    }
    let bis = (u + v).normalized().ok_or_else(|| bad(cmd, "the lines are parallel"))?;
    let center = pc + bis * (r / half.det_sin());
    let (da, db) = (if spent_a { short(len_a) } else { d }, if spent_b { short(len_b) } else { d });
    let (ta, tb, _, mut kept) = cut_corner(sk, la, lb, c, fa, fb, da, db, false, cmd)?;
    kept.moved.extend(split_moved);
    kept.carried = carried;
    let (qa, qb) = (sk.point(ta).unwrap_or_default(), sk.point(tb).unwrap_or_default());
    let ccw = (qa - center).cross(qb - center) > 0.0;
    let arc = if ccw {
        sk.add_arc(center, qa, qb, [None, Some(ta), Some(tb)], None)?
    } else {
        sk.add_arc(center, qb, qa, [None, Some(tb), Some(ta)], None)?
    };
    keep_guide_corner(sk, arc, [la, lb]);
    if !spent_a && !spent_b {
        let cons = vec![add_c(sk, ConstraintKind::Tangent { a: la, b: arc })?, add_c(sk, ConstraintKind::Tangent { a: lb, b: arc })?];
        return Ok((arc, cons, kept));
    }
    let id = |sk: &Sketch, i: usize| sk.curves.get(i).map(|c| c.id.clone()).unwrap_or_default();
    let arc_id = id(sk, arc);
    let mut cons = Vec::new();
    let mut stubs = Vec::new();
    for (((line, t, spent), far_id), (follow, support)) in
        [(la, ta, spent_a), (lb, tb, spent_b)].into_iter().zip(&far_ids).zip(follows.iter().zip(&supports))
    {
        if !spent {
            cons.push(add_c(sk, ConstraintKind::Tangent { a: line, b: arc })?);
            continue;
        }
        let Some(far) = sk.point_index(far_id) else { return Err(bad(cmd, "the line's far end is gone")) };
        // The arc ends where the line did. Tangent to the curve that already continues it, or to
        // the construction copy of this line when the far end is a corner.
        if let Some(cu) = sk.curves.get_mut(arc) {
            cu.kind.map_points(&|i| if i == t { far } else { i });
        }
        if let Some(n) = follow.as_ref().or(support.as_ref()).and_then(|name| sk.curve_index(name)) {
            cons.push(add_c(sk, ConstraintKind::Tangent { a: n, b: arc })?);
        }
        let stub = id(sk, line);
        kept.used_up.push(UsedUpLine { line: stub.clone(), construction: support.clone() });
        stubs.push(stub);
    }
    let stubs: Vec<usize> = stubs.iter().filter_map(|s| sk.curve_index(s)).collect();
    let before: Vec<(String, &'static str)> = sk.constraints.iter().map(|c| (c.id.clone(), c.kind.name())).collect();
    sk.remove_curves(&stubs);
    let left: std::collections::BTreeSet<&str> = sk.constraints.iter().map(|c| c.id.as_str()).collect();
    kept.dropped = before.into_iter().filter(|(id, _)| !left.contains(id.as_str())).collect();
    let arc = sk.curve_index(&arc_id).ok_or_else(|| bad(cmd, "the fillet arc is gone"))?;
    Ok((arc, cons, kept))
}

/// Fillet a corner where a line meets an arc, or two arcs meet: the arc of radius `r` touching
/// both, nearest the corner; both curves are cut back to it. None when the corner is not of
/// that kind.
fn round_corner(sk: &mut Sketch, p: &Value, r: f64, opened: Option<usize>, cmd: &str) -> Result<Option<(usize, Vec<String>, CornerKept)>> {
    let ends = |c: usize| match sk.curves.get(c).map(|c| &c.kind) {
        Some(CurveKind::Line { a, b }) | Some(CurveKind::Arc { a, b, .. }) => Some((*a, *b)),
        _ => None,
    };
    let (ca, cb, q) = if let Some(rf) = str_(p, "point") {
        let Some(q) = sk.resolve_point(rf) else { return Ok(None) };
        // The sides are the corner's own, as `corner_sides` takes them: a construction curve
        // ending here too is not one of them (#35322).
        match corner_sides(sk, q)[..] {
            [a, b] if ends(a).is_some() && ends(b).is_some() => (a, b, q),
            _ => return Ok(None),
        }
    } else {
        let (Some(a), Some(b)) = (str_(p, "a").and_then(|i| sk.curve_index(i)), str_(p, "b").and_then(|i| sk.curve_index(i))) else {
            return Ok(None);
        };
        let (Some((a0, a1)), Some((b0, b1))) = (ends(a), ends(b)) else { return Ok(None) };
        if sk.is_ellipse_axis(a) || sk.is_ellipse_axis(b) {
            return Ok(None);
        }
        let Some(q) = [a0, a1].into_iter().find(|x| *x == b0 || *x == b1) else { return Ok(None) };
        (a, b, q)
    };
    let (Some(sa), Some(sb), Some(pc)) = (sk.shape(ca), sk.shape(cb), sk.point(q)) else { return Ok(None) };
    let offsets = |sh: &Shape| -> Vec<Shape> {
        match *sh {
            Shape::Line { a, b } => match (b - a).normalized() {
                Some(d) => [1.0, -1.0].iter().map(|s| Shape::Line { a: a + d.perp() * (r * s), b: b + d.perp() * (r * s) }).collect(),
                None => Vec::new(),
            },
            Shape::Round { c, r: rr, .. } => {
                let mut v = vec![Shape::Round { c, r: rr + r, start: 0.0, sweep: TAU }];
                if rr - r > 1e-9 {
                    v.push(Shape::Round { c, r: rr - r, start: 0.0, sweep: TAU });
                }
                v
            }
        }
    };
    // A tangent point at a curve's other end would leave nothing of it (a quarter arc rounded
    // with its own radius was left as an arc of no length): that radius does not fit, as one too
    // large for two lines doesn't.
    let far = |c: usize| ends(c).map(|(a, b)| if a == q { b } else { a }).and_then(|f| sk.point(f));
    let (far_a, far_b) = (far(ca), far(cb));
    let used_up = |t: Vec2, end: Option<Vec2>| end.is_some_and(|e| t.dist(e) < TOL * 10.0);
    // Where the curves meet smoothly (a line along an arc's end, off by rounding), the round's
    // tangent points fall on the corner within rounding: an arc of no length, refused as such.
    let (mut smooth, mut short) = (false, false);
    let mut best: Option<(f64, Vec2, Vec2, Vec2)> = None;
    for oa in offsets(&sa) {
        for ob in offsets(&sb) {
            for cen in intersections(&oa, &ob) {
                let (ta, tb) = (sa.project(cen), sb.project(cen));
                if on_bounded(&sa, ta).is_none() || on_bounded(&sb, tb).is_none() {
                    continue;
                }
                if ta.dist(pc) < TOL * 10.0 || tb.dist(pc) < TOL * 10.0 {
                    smooth = true;
                    continue;
                }
                if used_up(ta, far_a) || used_up(tb, far_b) {
                    short = true;
                    continue;
                }
                // A newly opened circle has coincident ends: boundedness alone
                // admits both tangent points. Cut back the end on the picked side.
                if [(ca, &sa, ta), (cb, &sb, tb)].into_iter().any(|(ci, sh, tangent)| {
                    opened == Some(ci) && ends(ci).is_some_and(|(a, _)| if a == q { sh.param(tangent) > PI } else { sh.param(tangent) < PI })
                }) {
                    continue;
                }
                let score = ta.dist(pc) + tb.dist(pc);
                if best.is_none_or(|b| score < b.0) {
                    best = Some((score, cen, ta, tb));
                }
            }
        }
    }
    let (_, cen, ta, tb) = best.ok_or_else(|| {
        bad(cmd, if smooth && !short { "the curves meet smoothly there: there is no corner to round" } else { "that radius does not fit the corner" })
    })?;
    let (na, nb) = (sk.add_point(ta, None)?, sk.add_point(tb, None)?);
    for (c, n) in [(ca, na), (cb, nb)] {
        if let Some(cu) = sk.curves.get_mut(c) {
            cu.kind.map_points(&|i| if i == q { n } else { i });
        }
    }
    let ccw = (ta - cen).cross(tb - cen) > 0.0;
    let arc =
        if ccw { sk.add_arc(cen, ta, tb, [None, Some(na), Some(nb)], None)? } else { sk.add_arc(cen, tb, ta, [None, Some(nb), Some(na)], None)? };
    keep_guide_corner(sk, arc, [ca, cb]);
    let cons = vec![add_c(sk, ConstraintKind::Tangent { a: ca, b: arc })?, add_c(sk, ConstraintKind::Tangent { a: cb, b: arc })?];
    match keep_corner(sk, q, [(ca, na), (cb, nb)], false)? {
        Some(kept) => Ok(Some((arc, cons, kept))),
        None => {
            let arc_id = sk.curves.get(arc).map(|c| c.id.clone()).unwrap_or_default();
            sk.remove_points(&[q]);
            let arc = sk.curve_index(&arc_id).unwrap_or(arc);
            Ok(Some((arc, cons, CornerKept::default())))
        }
    }
}

#[derive(Clone, Copy)]
enum ChamferSecond {
    Equal,
    Distance(f64),
    Angle(f64), // Degrees, as entered.
}

fn chamfer_dimension_binding(doc: &mut solidcraft_doc::Document, on_sheet: bool, base: &str, value: f64, unit: &str, cmd: &str) -> Result<String> {
    let expression = format!("{value} {unit}");
    if on_sheet {
        return Ok(expression);
    }
    let taken: std::collections::BTreeSet<_> = doc
        .params
        .iter()
        .map(|p| p.name.as_str())
        .chain(doc.text_params.iter().map(|p| p.name.as_str()))
        .chain(doc.features.iter().flat_map(|f| f.param_names.iter().map(String::as_str)))
        .collect();
    let name = (1..=taken.len() + 1)
        .map(|index| if index == 1 { base.to_string() } else { format!("{base}_{index}") })
        .find(|name| !taken.contains(name.as_str()))
        .ok_or_else(|| bad(cmd, "no free chamfer parameter name"))?;
    Ok(doc.new_named_model_param(&name, &expression, unit)?)
}

fn chamfer(s: &mut Session, p: &Value, cmd: &str, distance: f64, second: ChamferSecond) -> Result<Value> {
    // A distance of zero or less is a wrong size, not a corner too short for it: say so, as the
    // fillet does for its radius.
    let named = [("distance", Some(distance)), ("distance2", if let ChamferSecond::Distance(d) = second { Some(d) } else { None })];
    if let Some((name, _)) = named.iter().find(|(_, v)| v.is_some_and(|v| v <= 1e-9)) {
        return Err(bad(cmd, format!("`{name}` must be positive")));
    }
    let corners = corner_list(p, cmd)?;
    let on_sheet = s.sheet_sketching();
    // The design sketch edited, whose features' offset-boundary profiles a released offset freezes.
    let design_sketch = if on_sheet { None } else { Some(sketch_store::target(s, p, cmd)?) };
    let live_driven = measured_now(s);
    let (out, info) = edit(s, p, cmd, false, |sk, doc| {
        // As a fillet does: a curve that is not there is named before a group refuses the corner.
        // A later corner's are looked up as it is cut (`chamfer_corner`), as in a fillet.
        for (i, q) in corners.iter().enumerate() {
            if i == 0 {
                check_corner_curves(sk, q, cmd)?;
            }
            refuse_group_corner(sk, q, cmd)?;
        }
        // A corner symmetric to another is cut with it (#18075).
        let corners = symmetric_corners(sk, &corners, cmd);
        for q in &corners {
            refuse_group_corner(sk, q, cmd)?;
        }
        let released = release_corner_offsets(sk, doc, live_driven.as_ref(), design_sketch, &corners, cmd)?;
        // Every corner is cut alike, in one edit: a corner that can't be cut refuses them all.
        // A corner named twice (its point, then its two lines, say) would be cut again where
        // the first cut left a new corner, so it is refused. Two lines that share no end are
        // brought to where they meet first, so that corner is found by its point too.
        let mut seen = std::collections::BTreeSet::new();
        let mut freed = Vec::new();
        for q in &corners {
            freed.extend(prepare_corner(sk, q, cmd)?);
            if let Ok((la, lb, c, _, _)) = corner(sk, q, cmd)
                && !seen.insert((c, la.min(lb), la.max(lb)))
            {
                return Err(bad(cmd, "a corner is listed twice"));
            }
        }
        // A drawing stores the expressions on the sheet. A model shares named parameters across
        // the selected corners: they are made with the first corner of two lines, which keeps its
        // sharp corner for the dimensions to measure from.
        let mut params: Option<[String; 2]> = None;
        let (mut lines, mut kept) = (Vec::new(), Vec::new());
        for q in &corners {
            // What this corner uses up, apart from what the other corners do.
            let drawn = drawn_ids(sk);
            // A corner with an arc, a conic or a spline as a side: both sides cut back exactly
            // and joined by a line. The corner goes, so no dimension measures from it.
            if corner(sk, q, cmd).is_err() && super::sketch_corner_freeform::curved_corner(sk, q) {
                let db = match second {
                    ChamferSecond::Equal => distance,
                    ChamferSecond::Distance(value) => value,
                    ChamferSecond::Angle(_) => {
                        return Err(bad(cmd, "not supported yet: a chamfer by a distance and an angle on a conic or a spline"));
                    }
                };
                if let Some(line) = super::sketch_corner_freeform::chamfer_freeform_corner(sk, q, distance, db, cmd)? {
                    follow_corners(doc, design_sketch, &drawn, sk, &ids_of(sk, &[line]));
                    lines.push(line);
                    kept.push(CornerKept::default());
                    continue;
                }
            }
            let params = match &params {
                Some(params) => params.clone(),
                None => {
                    let first = chamfer_dimension_binding(doc, on_sheet, "chamfer_distance", distance, "mm", cmd)?;
                    let other = match second {
                        ChamferSecond::Equal => first.clone(),
                        ChamferSecond::Distance(value) => chamfer_dimension_binding(doc, on_sheet, "chamfer_second_distance", value, "mm", cmd)?,
                        ChamferSecond::Angle(value) => chamfer_dimension_binding(doc, on_sheet, "chamfer_angle", value, "deg", cmd)?,
                    };
                    params.insert([first, other]).clone()
                }
            };
            let (l, k) = chamfer_corner(sk, q, cmd, distance, second, &params)?;
            follow_corners(doc, design_sketch, &drawn, sk, &ids_of(sk, &[l]));
            lines.push(l);
            kept.push(k);
        }
        Ok((ids_of(sk, &lines), kept_json(kept), released, freed))
    })?;
    let (curves, (virtual_corners, moved_to_virtual_corner), offset_released, freed) = out;
    reply(
        cmd,
        ChamferResult {
            curves,
            virtual_corners,
            moved_to_virtual_corner,
            offset_released,
            warning: freed_warning(&freed),
            sketch: info,
            created: None,
            param_warnings: Vec::new(),
        },
    )
}

/// Cut one corner (`point` or `a`, `b`) of two lines and dimension its inputs from the sharp
/// corner: the new line and what became of the corner.
fn chamfer_corner(sk: &mut Sketch, p: &Value, cmd: &str, distance: f64, second: ChamferSecond, params: &[String; 2]) -> Result<(usize, CornerKept)> {
    check_corner_curves(sk, p, cmd)?;
    prepare_corner(sk, p, cmd)?;
    let (la, lb, c, fa, fb) = corner(sk, p, cmd)?;
    let (pc, pa, pb) = (sk.point(c).unwrap_or_default(), sk.point(fa).unwrap_or_default(), sk.point(fb).unwrap_or_default());
    let (u, v) = ((pa - pc).normalized().unwrap_or(Vec2::X), (pb - pc).normalized().unwrap_or(Vec2::Y));
    let corner_angle = u.cross(v).det_atan2(u.dot(v)).abs();
    // Lines in line with each other, or lying on each other, have no corner to cut, as a
    // fillet refuses them: on two lines lying on each other the chamfer was a line of no
    // length between their cut-back ends.
    if !(2e-6..=std::f64::consts::PI - 2e-9).contains(&corner_angle) {
        return Err(bad(cmd, "the lines are parallel"));
    }
    let db = match second {
        ChamferSecond::Equal => distance,
        ChamferSecond::Distance(value) => value,
        ChamferSecond::Angle(value) => {
            // Triangle corner–Ta–Tb: the entered angle is at Ta.
            let angle = value.to_radians();
            let opposite = PI - angle - corner_angle;
            if !(angle > 1e-6 && opposite > 1e-6) {
                return Err(bad(cmd, "that angle does not meet the other line"));
            }
            distance * angle.det_sin() / opposite.det_sin()
        }
    };
    // Keep the sharp corner even when no existing dimension measures to it. Its index stays
    // stable, and PointOnCurve constraints hold it at the intersection of the two sides.
    let (ta, tb, _, kept) = cut_corner(sk, la, lb, c, fa, fb, distance, db, true, cmd)?;
    let line = sk.add_line_pts(ta, tb, None)?;
    keep_guide_corner(sk, line, [la, lb]);
    sk.add_constraint(ConstraintKind::Distance { p: c, q: ta, value: distance }, Some(params[0].clone()))?;
    let other = match second {
        ChamferSecond::Angle(value) => {
            let (a, b) = if u.cross(v) > 0.0 { (line, la) } else { (la, line) };
            // The entered angle looks toward the corner, opposite a side stored from Ta out.
            let flip = matches!(sk.curves.get(la).map(|c| &c.kind), Some(CurveKind::Line { a, .. }) if *a == ta);
            ConstraintKind::Angle { a, b, value: value.to_radians(), flip }
        }
        _ => ConstraintKind::Distance { p: c, q: tb, value: db },
    };
    sk.add_constraint(other, Some(params[1].clone()))?;
    Ok((line, kept))
}

/// The checks and joins before a chamfer cuts a corner. Running them again on a corner already
/// prepared changes nothing. Returns the projected curves whose link was broken.
fn prepare_corner(sk: &mut Sketch, p: &Value, cmd: &str) -> Result<Vec<String>> {
    refuse_spatial_corner(sk, p, cmd)?;
    refuse_infinite_corner(sk, p, cmd)?;
    refuse_offset_corner(sk, p, cmd)?;
    let freed = break_linked_sides(sk, p, cmd)?;
    weld_corner(sk, p);
    meet_lines(sk, p, cmd)?;
    Ok(freed)
}

fn chamfer_equal(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.chamfer.equal_distance";
    let d = num(p, "distance").ok_or_else(|| bad(cmd, "`distance` must be a number"))?;
    chamfer(s, p, cmd, d, ChamferSecond::Equal)
}

fn chamfer_two(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.chamfer.two_distance";
    let d = num(p, "distance").ok_or_else(|| bad(cmd, "`distance` must be a number"))?;
    let d2 = num(p, "distance2").ok_or_else(|| bad(cmd, "`distance2` must be a number"))?;
    chamfer(s, p, cmd, d, ChamferSecond::Distance(d2))
}

fn chamfer_dist_angle(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.chamfer.distance_angle";
    let d = num(p, "distance").ok_or_else(|| bad(cmd, "`distance` must be a number"))?;
    let a = num(p, "angle").ok_or_else(|| bad(cmd, "`angle` must be a number (degrees)"))?;
    chamfer(s, p, cmd, d, ChamferSecond::Angle(a))
}

// ---------------------------------------------------------------------------------------------
// Offset

/// Ends this close are one corner. Profile finding joins ends at the same distance, so a loop
/// the sketch already treats as one profile offsets as one chain.
const ENDPOINT_JOIN: f64 = 1e-4;

/// The most picks tried, one more at a time in the order they were picked, to find the ones that
/// first close a chain. Each try walks the chain again, so hostile input stays bounded.
const CLOSING_TRIES: usize = 64;

/// Curves of the connected chain through `start` (joined where two curves meet), in
/// order, with whether each is walked from its stored start (`a`) to its end (`b`); whether the
/// chain is closed; and the stray picks to leave alone (see below).
///
/// A corner counts when the curves share the point, when a coincident constraint makes the two
/// ends one point, or when the ends simply lie on each other. The offset then trims a corner
/// that runs past the crossing and extends one that stops short, so the new curves intersect.
///
/// Where more than two curves meet, the chain goes on only through the one picked curve there,
/// and ends at the corner when none or several are picked. On an arch (a rectangle with an arc on
/// its top line), the arc alone or the top line alone offsets on its own, one side offsets the
/// three sides below the arc, and the picks that close a shape (the arc and three sides, or a
/// side and the top line) offset that closed shape with every corner joined.
///
/// `picks` are in the order they were picked. Once the picks so far close a chain, that closed
/// chain is the shape: a curve picked after it that meets it at a corner is a stray, which would
/// otherwise leave two picked ways at that corner and break the chain open. Strays come back so
/// the offset leaves them out instead of offsetting them on their own. A pick outside `pool`
/// (a construction line on a corner of drawn curves) never breaks the chain and is no stray.
///
/// A construction curve that is not picked and runs across the curve it would follow (or across the
/// first one) is a helper line, not the outline's next piece: where it is the only way on, the
/// chain ends before it, as an offset of the two together would cross itself (#37106).
fn chain(sk: &Sketch, start: usize, pool: &[usize], picks: &[usize]) -> (Vec<(usize, bool)>, bool, Vec<usize>) {
    chain_with(sk, start, pool, picks, false)
}

/// [`chain`], which with `helpers` goes on along a helper line too.
fn chain_with(sk: &Sketch, start: usize, pool: &[usize], picks: &[usize], helpers: bool) -> (Vec<(usize, bool)>, bool, Vec<usize>) {
    // Ends joined by a coincident constraint are one joint, as well as a shared point: lines drawn
    // one by one meet at their own points, held together by constraints, and must chain the same
    // (else each is offset on its own, to the left of the way it was drawn).
    let groups = coincident_points(sk);
    let root = |i: usize| groups.get(i).copied().unwrap_or(i);
    let endpoints: Vec<_> = sk.curves.iter().map(|c| c.kind.ends().map(|(a, b)| (root(a), root(b)))).collect();
    let ends = |c: usize| endpoints.get(c).copied().flatten();
    let Some((s0, s1)) = ends(start) else { return (vec![(start, true)], true, Vec::new()) };
    let mut parent: Vec<usize> = (0..sk.points.len()).collect();
    for constraint in &sk.constraints {
        if let ConstraintKind::Coincident { p, q } = constraint.kind {
            union_points(&mut parent, p, q);
        }
    }
    let group: Vec<usize> = (0..parent.len()).map(|i| find_point(&mut parent, i)).collect();
    let same = |a: usize, b: usize| -> bool {
        if a == b {
            return true;
        }
        if group.get(a).zip(group.get(b)).is_some_and(|(x, y)| x == y) {
            return true;
        }
        match (sk.point(a), sk.point(b)) {
            (Some(p), Some(q)) if p.is_finite() && q.is_finite() => p.dist(q) <= ENDPOINT_JOIN,
            _ => false,
        }
    };
    let meets = |c: usize, at: usize| {
        #[cfg(test)]
        CHAIN_MEETS.with(|n| n.set(n.get() + 1));
        ends(c).is_some_and(|(a, b)| same(a, at) || same(b, at))
    };
    // The pool curves that may meet the corner `at`, in pool order (see [`EndIndex`]); `meets`
    // still decides each one, so a corner is not tested against the whole pool.
    let joint = |p: usize| group.get(p).copied().unwrap_or(p);
    let index = EndIndex::new(sk, pool, ends, joint);
    let near = |at: usize| -> Vec<usize> { index.candidates(joint(at), sk.point(at)).into_iter().filter_map(|i| pool.get(i).copied()).collect() };
    // Asked again for each try below, so every pair is worked out once.
    let known = std::cell::RefCell::new(std::collections::HashMap::<(usize, usize), bool>::new());
    let runs_across = |c: usize, over: usize| -> bool {
        if !sk.curves.get(c).is_some_and(|c| c.construction) {
            return false;
        }
        if let Some(crosses) = known.borrow().get(&(c, over)) {
            return *crosses;
        }
        let crosses = cross_between_ends(sk, c, over);
        known.borrow_mut().insert((c, over), crosses);
        crosses
    };
    let walk = |picked: &[usize]| -> (Vec<(usize, bool)>, bool) {
        let next = |from: usize, at: usize, used: &[usize]| -> Option<usize> {
            let others: Vec<usize> = near(at).into_iter().filter(|c| *c != from && meets(*c, at)).collect();
            let helper = |c: usize| !helpers && !picks.contains(&c) && c != start && (runs_across(c, from) || runs_across(c, start));
            let chosen = match others.as_slice() {
                [only] if helper(*only) => return None,
                [only] => *only,
                _ => match others.iter().copied().filter(|c| picked.contains(c)).collect::<Vec<_>>().as_slice() {
                    [only] => *only,
                    _ => return None,
                },
            };
            (!used.contains(&chosen)).then_some(chosen)
        };
        let mut fwd = vec![(start, true)];
        let mut used = vec![start];
        let (mut cur, mut at) = (start, s1);
        while let Some(n) = next(cur, at, &used) {
            let Some((a, b)) = ends(n) else { break };
            let forward = same(a, at);
            fwd.push((n, forward));
            used.push(n);
            cur = n;
            at = if forward { b } else { a };
            if used.len() > 10_000 {
                break;
            }
        }
        if fwd.len() > 1 && same(at, s0) {
            return (fwd, true);
        }
        // Walk backwards from the start. Coming round to the corner where the forward walk
        // stopped closes the chain: a side and the top line of an arch, picked, stop the forward
        // walk at the arc's foot and the backward walk reaches it round the rectangle.
        let stopped = at;
        let (mut cur, mut at) = (start, s0);
        let mut back = Vec::new();
        while let Some(n) = next(cur, at, &used) {
            let Some((a, b)) = ends(n) else { break };
            let forward = same(b, at);
            back.push((n, forward));
            used.push(n);
            cur = n;
            at = if forward { a } else { b };
            if used.len() > 10_000 {
                break;
            }
        }
        let joined = !back.is_empty() && same(at, stopped);
        back.reverse();
        back.extend(fwd);
        (back, joined)
    };
    // Fewer picks go first: all of them together can close another shape than the first ones did
    // (the arc and a side of an arch close its outline, but with the top line picked too, the walk
    // from the arc closes at the top line). Picks decide only where more than two curves meet; one
    // with no such end changes nothing, so the picks before it walk the same chain.
    let branch = |c: usize| ends(c).is_some_and(|(a, b)| [a, b].into_iter().any(|at| near(at).into_iter().filter(|o| meets(*o, at)).count() > 2));
    let (order, closed) = (1..=picks.len())
        .filter(|k| *k == 1 || picks.get(k - 1).is_some_and(|c| branch(*c)))
        .take(CLOSING_TRIES)
        .find_map(|k| picks.get(..k).map(walk).filter(|w| w.1))
        .unwrap_or_else(|| walk(picks));
    let strays = if closed {
        let corners: Vec<usize> = order.iter().filter_map(|(c, _)| ends(*c)).flat_map(|(a, b)| [a, b]).collect();
        let in_pool: std::collections::HashSet<usize> = pool.iter().copied().collect();
        let stray = |p: &usize| in_pool.contains(p) && !order.iter().any(|(c, _)| c == p) && corners.iter().any(|at| meets(*p, *at));
        picks.iter().copied().filter(stray).collect()
    } else {
        Vec::new()
    };
    (order, closed, strays)
}

/// Whether curves `a` and `b`, one of them free-form, cross away from their ends. Where they only
/// touch, or run on smoothly into each other, they don't.
fn cross_between_ends(sk: &Sketch, a: usize, b: usize) -> bool {
    /// The cosine of the smallest angle that counts as a crossing, 0.001 rad.
    const ALONG: f64 = 1.0 - 5e-7;
    super::sketch_freeform::inner_crossings(sk, a, b).into_iter().any(|at| {
        let (Some((u, _)), Some((v, _))) = (walk_dir_near(sk, a, true, at), walk_dir_near(sk, b, true, at)) else { return false };
        solidcraft_kernel::direction_cosine([u.x, u.y, 0.0], [v.x, v.y, 0.0]).is_some_and(|cos| cos.abs() < ALONG)
    })
}

fn find_point(parent: &mut [usize], mut i: usize) -> usize {
    let mut top = i;
    while parent.get(top).copied().unwrap_or(top) != top {
        top = parent[top];
    }
    while i != top {
        let next = parent.get(i).copied().unwrap_or(top);
        if let Some(slot) = parent.get_mut(i) {
            *slot = top;
        }
        i = next;
    }
    top
}

fn union_points(parent: &mut [usize], a: usize, b: usize) {
    if a >= parent.len() || b >= parent.len() {
        return;
    }
    let (a, b) = (find_point(parent, a), find_point(parent, b));
    if a != b
        && let Some(slot) = parent.get_mut(b)
    {
        *slot = a;
    }
}

#[cfg(test)]
thread_local! {
    /// How many times [`chain`] tested whether a curve meets a corner, on this thread (tests).
    static CHAIN_MEETS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The grid cell of [`EndIndex`]: ten times [`ENDPOINT_JOIN`].
const END_CELL: f64 = 10.0 * ENDPOINT_JOIN;

/// How far from the origin an end goes in [`EndIndex`]'s grid. Within it a coordinate divided by
/// [`END_CELL`] is at most 1e12, which rounds by less than 2e-4 of a cell.
const END_GRID_REACH: f64 = 1e9;

/// The ends of a pool's curves, so [`chain`] finds the curves that may meet a corner without
/// testing the whole pool at every step of every walk. It only picks candidates: `meets` still
/// decides each one, and the candidates come back in pool order, so the walks are unchanged.
///
/// In [`chain`] two ends are one corner when they are the same point, are in one coincident
/// group, or are both finite and at most [`ENDPOINT_JOIN`] apart. An end's joint is its group, or
/// the end itself when it is no sketch point; groups are sketch point indices, so the two never
/// mix and equal joints are exactly the first two cases. For the third, an end within
/// [`END_GRID_REACH`] has a grid cell. Two such ends at most [`ENDPOINT_JOIN`] apart are at most a
/// tenth of a cell apart on each axis, and once divided and rounded still less than one cell, so
/// their cells are the same or neighbours. A finite end further out is a candidate at every
/// corner, and a corner further out takes the whole pool. A non-finite end joins only by its
/// joint, as a corner with no point or a non-finite one does.
struct EndIndex {
    /// Pool positions by the joint of one of their ends.
    by_joint: std::collections::HashMap<usize, Vec<usize>>,
    /// Pool positions by the grid cell of one of their finite ends within reach.
    by_cell: std::collections::HashMap<(i64, i64), Vec<usize>>,
    /// Pool positions with a finite end out of reach.
    far: Vec<usize>,
    len: usize,
}

impl EndIndex {
    fn new(sk: &Sketch, pool: &[usize], ends: impl Fn(usize) -> Option<(usize, usize)>, joint: impl Fn(usize) -> usize) -> Self {
        let mut index = Self { by_joint: Default::default(), by_cell: Default::default(), far: Vec::new(), len: pool.len() };
        for (i, c) in pool.iter().enumerate() {
            let Some((a, b)) = ends(*c) else { continue };
            for end in [a, b] {
                index.by_joint.entry(joint(end)).or_default().push(i);
                if let Some(p) = sk.point(end).filter(|p| p.is_finite()) {
                    match end_cell(p) {
                        Some(cell) => index.by_cell.entry(cell).or_default().push(i),
                        None => index.far.push(i),
                    }
                }
            }
        }
        index
    }

    /// The pool positions that may meet a corner, from its joint and its point, in pool order.
    fn candidates(&self, joint: usize, at: Option<Vec2>) -> Vec<usize> {
        let mut found: Vec<usize> = self.by_joint.get(&joint).cloned().unwrap_or_default();
        if let Some(p) = at.filter(|p| p.is_finite()) {
            let Some((x, y)) = end_cell(p) else { return (0..self.len).collect() };
            for cell in [-1, 0, 1].into_iter().flat_map(|dx| [-1, 0, 1].map(|dy| (x + dx, y + dy))) {
                found.extend(self.by_cell.get(&cell).into_iter().flatten());
            }
            found.extend(&self.far);
        }
        found.sort_unstable();
        found.dedup();
        found
    }
}

/// The grid cell of a finite end in [`EndIndex`], or `None` beyond [`END_GRID_REACH`].
fn end_cell(p: Vec2) -> Option<(i64, i64)> {
    (p.x.abs() <= END_GRID_REACH && p.y.abs() <= END_GRID_REACH).then(|| ((p.x / END_CELL).floor() as i64, (p.y / END_CELL).floor() as i64))
}

/// An offset piece: shape walked in chain direction, offset by `d` to the left.
#[derive(Clone)]
enum Piece {
    Line(Vec2, Vec2),
    /// Centre point index, centre, radius, start point, end point (walk direction), ccw walk.
    Arc(usize, Vec2, f64, Vec2, Vec2, bool),
    /// A free-form curve's offset, sampled in walk direction (made into a fit spline).
    Free(Vec<Vec2>),
}

fn offset_piece(sk: &Sketch, c: usize, forward: bool, d: f64) -> Option<Piece> {
    match sk.curves.get(c)?.kind {
        CurveKind::Line { a, b } => {
            let (mut p, mut q) = (sk.point(a)?, sk.point(b)?);
            if !forward {
                std::mem::swap(&mut p, &mut q);
            }
            let n = (q - p).normalized()?.perp();
            Some(Piece::Line(p + n * d, q + n * d))
        }
        CurveKind::Arc { c: ci, a, b } => {
            let (cc, pa, pb) = (sk.point(ci)?, sk.point(a)?, sk.point(b)?);
            let r = cc.dist(pa);
            // Walking counter-clockwise, left is toward the centre.
            let nr = cad_geom::sketch::arc_copy_radius(r, forward, d)?;
            let at = |q: Vec2| cc + (q - cc).normalized().unwrap_or(Vec2::X) * nr;
            let (s, e) = if forward { (at(pa), at(pb)) } else { (at(pb), at(pa)) };
            Some(Piece::Arc(ci, cc, nr, s, e, forward))
        }
        CurveKind::Circle { .. } => None,
        // Free-form: offset the curve's samples along their normals.
        _ => {
            let mut poly = sk.polyline(c);
            if !forward {
                poly.reverse();
            }
            let n = poly.len();
            let pts: Vec<Vec2> = (0..n)
                .filter_map(|i| {
                    let (a, b) = (poly.get(i.saturating_sub(1))?, poly.get((i + 1).min(n - 1))?);
                    let t = (*b - *a).normalized()?;
                    Some(*poly.get(i)? + t.perp() * d)
                })
                .collect();
            (pts.len() >= 2).then_some(Piece::Free(pts))
        }
    }
}

fn piece_shape(p: &Piece) -> Shape {
    match p {
        Piece::Line(a, b) => Shape::Line { a: *a, b: *b },
        Piece::Arc(_, c, r, ..) => Shape::Round { c: *c, r: *r, start: 0.0, sweep: TAU },
        Piece::Free(v) => Shape::Line { a: v.first().copied().unwrap_or_default(), b: v.last().copied().unwrap_or_default() },
    }
}

/// Distance from `q` to an offset piece.
fn piece_dist(p: &Piece, q: Vec2) -> f64 {
    match p {
        Piece::Free(v) => v
            .windows(2)
            .map(|w| {
                let (a, b) = (w[0], w[1]);
                let t = if (b - a).len2() > 0.0 { ((q - a).dot(b - a) / (b - a).len2()).clamp(0.0, 1.0) } else { 0.0 };
                q.dist(a + (b - a) * t)
            })
            .fold(f64::INFINITY, f64::min),
        _ => piece_shape(p).dist(q),
    }
}

/// A line or an arc of a chain as the chain walks it, from `from` to `to`; an arc turns round
/// `c` anticlockwise when `ccw`.
#[derive(Clone, Copy)]
enum Walked {
    Line { from: Vec2, to: Vec2 },
    Arc { c: Vec2, from: Vec2, to: Vec2, ccw: bool },
}

fn cross2(u: Vec2, v: Vec2) -> f64 {
    u.x * v.y - u.y * v.x
}

impl Walked {
    fn of(sk: &Sketch, curve: usize, forward: bool) -> Option<Walked> {
        match sk.curves.get(curve)?.kind {
            CurveKind::Line { a, b } => {
                let (a, b) = (sk.point(a)?, sk.point(b)?);
                Some(if forward { Walked::Line { from: a, to: b } } else { Walked::Line { from: b, to: a } })
            }
            CurveKind::Arc { c, a, b } => {
                let (c, a, b) = (sk.point(c)?, sk.point(a)?, sk.point(b)?);
                Some(if forward { Walked::Arc { c, from: a, to: b, ccw: true } } else { Walked::Arc { c, from: b, to: a, ccw: false } })
            }
            _ => None,
        }
    }
    fn ends(&self) -> (Vec2, Vec2) {
        match *self {
            Walked::Line { from, to } | Walked::Arc { from, to, .. } => (from, to),
        }
    }
    /// An arc's centre, radius, and its anticlockwise start and sweep (the sketch's arc, `a` to
    /// `b`, whichever way the chain walks it).
    fn circle(&self) -> Option<(Vec2, f64, Vec2, f64)> {
        let Walked::Arc { c, from, to, ccw } = *self else { return None };
        let (a, b) = if ccw { (from, to) } else { (to, from) };
        Some((c, (a - c).len(), a, ((b - c).angle() - (a - c).angle()).rem_euclid(TAU)))
    }
    /// The point of the piece nearest `q`, and the way the chain runs there.
    fn nearest(&self, q: Vec2) -> (Vec2, Vec2) {
        match *self {
            Walked::Line { from, to } => {
                let along = to - from;
                let t = if along.len2() > 0.0 { ((q - from).dot(along) / along.len2()).clamp(0.0, 1.0) } else { 0.0 };
                (from + along * t, along)
            }
            Walked::Arc { c, from, to, ccw } => {
                let (centre, r, a, sweep) = self.circle().unwrap_or((c, 0.0, from, 0.0));
                let w = q - centre;
                let on_span = w.len2() > 0.0 && (w.angle() - (a - centre).angle()).rem_euclid(TAU) <= sweep;
                let p = if on_span {
                    centre + w * (r / w.len())
                } else if q.dist(from) <= q.dist(to) {
                    from
                } else {
                    to
                };
                // Anticlockwise the way on is the radius turned a quarter left.
                let radial = p - centre;
                let tangent = Vec2::new(-radial.y, radial.x);
                (p, if ccw { tangent } else { tangent * -1.0 })
            }
        }
    }
}

/// Whether `q` is on the left of a chain of lines and arcs, as it is walked, or `None` when
/// the chain has another kind of curve. A closed chain is a loop, so the side is inside or
/// outside it: the loop's winding number round `q`, counted on its own lines and arcs, is
/// positive inside an anticlockwise loop and negative inside a clockwise one; outside, the
/// loop's signed area (its chord polygon and each arc's segment) gives its way round. An open chain has no
/// inside: `q` is on the side of the piece whose nearest point to it is nearest, read off the
/// way the chain runs at that point. Two pieces as near meet there, tangent on a smooth chain,
/// so either gives the same side.
fn chain_side(sk: &Sketch, order: &[(usize, bool)], closed: bool, q: Vec2) -> Option<bool> {
    let pieces = order.iter().map(|(i, f)| Walked::of(sk, *i, *f)).collect::<Option<Vec<_>>>()?;
    if !closed {
        let (mut best, mut left) = (f64::INFINITY, None);
        for piece in &pieces {
            let (p, along) = piece.nearest(q);
            let d = q.dist(p);
            if d < best {
                (best, left) = (d, Some(cross2(along, q - p) >= 0.0));
            }
        }
        return left;
    }
    // The winding number counts the loop's crossings of the ray from `q` toward +x, up +1 and
    // down -1, each crossing taken on a stretch of the loop that only rises or only falls, with
    // its lower end counted and its upper end not, so a joint on the ray counts once. The gaps
    // between pieces' ends (where a chain joins ends that are merely close) are stretches too.
    let (mut winding, mut area2) = (0i64, 0.0);
    let cross_line = |p0: Vec2, p1: Vec2| {
        let turn = cross2(p1 - p0, q - p0);
        if p0.y <= q.y && q.y < p1.y && turn > 0.0 {
            1
        } else if p1.y <= q.y && q.y < p0.y && turn < 0.0 {
            -1
        } else {
            0
        }
    };
    for (k, piece) in pieces.iter().enumerate() {
        let (from, to) = piece.ends();
        let next = pieces.get((k + 1) % pieces.len()).map_or(from, |n| n.ends().0);
        area2 += cross2(from, to) + cross2(to, next);
        winding += cross_line(to, next);
        match (*piece, piece.circle()) {
            (Walked::Line { .. }, _) => winding += cross_line(from, to),
            (Walked::Arc { ccw, .. }, Some((c, r, a, sweep))) => {
                let way = if ccw { 1.0 } else { -1.0 };
                // The region between the arc and its chord, its own way round.
                area2 += way * r * r * (sweep - sweep.det_sin());
                // Split at the top and bottom of the circle, where it stops rising or falling;
                // the arc's own ends stay its points, so they meet the next pieces exactly.
                let start = (a - c).angle();
                let mut cuts = vec![(start, a)];
                let mut turn = ((start - FRAC_PI_2) / PI).floor() + 1.0;
                while FRAC_PI_2 + turn * PI < start + sweep {
                    let t = FRAC_PI_2 + turn * PI;
                    cuts.push((t, c + Vec2::new(r * t.det_cos(), r * t.det_sin())));
                    turn += 1.0;
                }
                let end = if ccw { to } else { from };
                cuts.push((start + sweep, end));
                for w in cuts.windows(2) {
                    let &[(t0, p0), (t1, p1)] = w else { continue };
                    let (lo, hi) = if p0.y <= p1.y { (p0.y, p1.y) } else { (p1.y, p0.y) };
                    if lo > q.y || q.y >= hi {
                        continue;
                    }
                    // Right or left half of the circle, by the stretch's middle.
                    let half = if ((t0 + t1) * 0.5).det_cos() >= 0.0 { 1.0 } else { -1.0 };
                    let x = c.x + half * (r * r - (q.y - c.y) * (q.y - c.y)).max(0.0).sqrt();
                    if x > q.x {
                        // Rising anticlockwise, walked the arc's own way.
                        let rises = (p1.y > p0.y) == ccw;
                        winding += if rises { 1 } else { -1 };
                    }
                }
            }
            _ => {}
        }
    }
    Some(if winding != 0 { winding > 0 } else { area2 < 0.0 })
}

/// One side of an offset. The curves created at the signed distance, the parallel constraints
/// added with them, and the association when the boundary carries an offset topology.
struct Side {
    distance: f64,
    curves: Vec<String>,
    constraints: Vec<String>,
    association: Option<String>,
    param: Option<String>,
}

/// The signed distances an offset runs at. One side is the distance as given. `symmetric` is the
/// same distance each way. `distance2` is an
/// independent distance the other way, as `distance2` means for `solid.extrude`. The primary side
/// comes first, so a one-sided caller reads the same first entry it always did.
fn offset_runs(d: f64, symmetric: bool, distance2: Option<f64>) -> Vec<f64> {
    match (symmetric, distance2) {
        (true, _) => vec![d.abs(), -d.abs()],
        (_, Some(second)) => vec![d, -second * d.signum()],
        _ => vec![d],
    }
}

/// A walked chain and its sources, piece for piece.
type Walk = (Vec<(usize, bool)>, Vec<(String, bool)>);

/// The walked chain without the arcs its offset at `d` uses up (#11251), and the sources beside
/// them. A fillet whose radius is no larger than the distance has no copy; the copies of the two
/// curves it joins cross before either gets to it, so they meet there in a corner. An arc stays,
/// and the offset is refused as before, where a curve beside it has no copy either, where the
/// two copies don't cross between their own ends, and where too little of the chain would be left.
fn without_used_up_arcs(sk: &Sketch, order: &[(usize, bool)], sources: &[(String, bool)], closed: bool, d: f64) -> (Walk, Vec<String>) {
    let whole = || ((order.to_vec(), sources.to_vec()), Vec::new());
    let n = order.len();
    if n != sources.len() {
        return whole();
    }
    let pieces: Vec<Option<Piece>> = order.iter().map(|(c, f)| offset_piece(sk, *c, *f, d)).collect();
    let ends = |p: &Piece| match p {
        Piece::Line(a, b) => Some((*a, *b)),
        Piece::Arc(_, _, _, s, e, _) => Some((*s, *e)),
        Piece::Free(_) => None,
    };
    // How far along a copy a point lies: 0 where it starts, 1 where it ends.
    let along = |p: &Piece, at: Vec2| match p {
        Piece::Line(a, b) => cad_geom::sketch::along_segment(*a, *b, at),
        Piece::Arc(_, c, _, s, e, ccw) => cad_geom::sketch::along_arc(*c, (*s, *e), *ccw, at),
        Piece::Free(_) => None,
    };
    // For an arc without a copy, the pieces before and after it and how far along each they cross.
    let used_up = |k: usize| -> Option<[(usize, f64); 2]> {
        let arc = order.get(k).and_then(|(c, _)| sk.curves.get(*c)).is_some_and(|c| matches!(c.kind, CurveKind::Arc { .. }));
        if !arc || pieces.get(k)?.is_some() || (!closed && (k == 0 || k + 1 == n)) {
            return None;
        }
        let (i, j) = ((k + n - 1) % n, (k + 1) % n);
        if i == j {
            return None;
        }
        let (x, y) = (pieces.get(i)?.as_ref()?, pieces.get(j)?.as_ref()?);
        let (end, start) = (ends(x)?.1, ends(y)?.0);
        // A distance of just the radius: the two copies end where the round had its centre.
        if end.dist(start) < TOL * 10.0 {
            return Some([(i, 1.0), (j, 0.0)]);
        }
        let guess = (end + start) * 0.5;
        let at = intersections(&piece_shape(x), &piece_shape(y)).into_iter().min_by(|a, b| a.dist(guess).total_cmp(&b.dist(guess)))?;
        let (last, first) = (along(x, at)?, along(y, at)?);
        ((0.0..=1.0).contains(&last) && (0.0..=1.0).contains(&first)).then_some([(i, last), (j, first)])
    };
    let gone: Vec<Option<[(usize, f64); 2]>> = (0..n).map(used_up).collect();
    // A piece cut at both ends has to have something left between the cuts.
    let cut = |k: usize, side: usize| gone.iter().flatten().filter_map(|g| g.get(side)).find(|(i, _)| *i == k).map(|(_, t)| *t);
    let eaten = (0..n).any(|k| matches!((cut(k, 1), cut(k, 0)), (Some(first), Some(last)) if first >= last));
    let kept: Walk = order.iter().zip(sources).zip(&gone).filter(|(_, gone)| gone.is_none()).map(|((o, s), _)| (*o, s.clone())).unzip();
    // A closed outline keeps three pieces, an open chain two.
    if eaten || kept.0.len() < if closed { 3 } else { 2 } {
        return whole();
    }
    let beside = gone.iter().flatten().flatten().filter_map(|(i, _)| sources.get(*i).map(|s| s.0.clone())).collect();
    (kept, beside)
}

/// The walked chain without the straight pieces its offset at `d` has no room for (#32535). A
/// line whose two neighbours' copies meet before its own copy starts is overrun: a short line
/// across a corner, offset inward by more than it reaches. Its neighbours then meet at their own
/// crossing and the line has no copy, as a corner is trimmed back to the crossing. A line is
/// only left out when both neighbours keep a copy of their own and those copies cross, so an
/// outline too small for the distance as a whole keeps all its pieces and is refused as before.
/// One line goes at a time, and what is left is looked at again. The arcs the distance uses up go
/// before any line ([`without_used_up_arcs`]), and a line beside one stays: the offset's refresh
/// looks for one curve where it left something out.
fn without_overrun_lines(sk: &Sketch, order: &[(usize, bool)], sources: &[(String, bool)], closed: bool, d: f64) -> Walk {
    let ((mut order, mut sources), beside) = without_used_up_arcs(sk, order, sources, closed, d);
    if order.len() != sources.len() {
        return (order, sources);
    }
    loop {
        let n = order.len();
        // A closed outline keeps three pieces, an open chain two.
        if n <= if closed { 3 } else { 2 } {
            break;
        }
        let Some(pieces) = order.iter().map(|(c, f)| offset_piece(sk, *c, *f, d)).collect::<Option<Vec<Piece>>>() else { break };
        let ends = |p: &Piece| match p {
            Piece::Line(a, b) => Some((*a, *b)),
            Piece::Arc(_, _, _, s, e, _) => Some((*s, *e)),
            Piece::Free(_) => None,
        };
        // Where the copies of pieces `i` and `j` meet, when they do.
        let meet = |i: usize, j: usize| -> Option<Vec2> {
            let (x, y) = (pieces.get(i)?, pieces.get(j)?);
            let (e, s0) = (ends(x)?.1, ends(y)?.0);
            if e.dist(s0) < TOL * 10.0 {
                return Some(e);
            }
            let guess = (e + s0) * 0.5;
            intersections(&piece_shape(x), &piece_shape(y)).into_iter().min_by(|a, b| a.dist(guess).total_cmp(&b.dist(guess)))
        };
        let before = |k: usize| if k > 0 { Some(k - 1) } else { closed.then_some(n - 1) };
        let after = |k: usize| if k + 1 < n { Some(k + 1) } else { closed.then_some(0) };
        // Whether line `k`'s copy is run over: its joints come out reversed, or meet.
        let overrun = |k: usize| -> bool {
            let Some(Piece::Line(a, b)) = pieces.get(k) else { return false };
            let (Some(i), Some(j)) = (before(k), after(k)) else { return false };
            matches!((meet(i, k), meet(k, j)), (Some(ja), Some(jb)) if (jb - ja).dot(*b - *a) <= TOL * a.dist(*b))
        };
        let gone = (0..n).find(|k| {
            let (Some(i), Some(j)) = (before(*k), after(*k)) else { return false };
            overrun(*k)
                && sources.get(*k).is_some_and(|(id, _)| !beside.contains(id))
                && !overrun(i)
                && !overrun(j)
                && i != j
                && pieces.get(i).zip(pieces.get(j)).is_some_and(|(x, y)| !intersections(&piece_shape(x), &piece_shape(y)).is_empty())
        });
        let Some(gone) = gone else { break };
        order.remove(gone);
        sources.remove(gone);
    }
    (order, sources)
}

/// Build one side of a chain offset at the signed distance `d`. `order` and `sources` are the
/// walked chain, computed once before anything is created so a second side walks the same
/// curves rather than a pool the first side has already grown.
fn offset_side(sk: &mut Sketch, cmd: &str, order: &[(usize, bool)], sources: &[(String, bool)], closed: bool, d: f64) -> Result<Side> {
    let mut made = Vec::new();
    let mut cons = Vec::new();
    let fit = if closed { sk.convex_offset_fit(sources, d)? } else { ConvexOffsetFit::Unsuitable };
    if fit == ConvexOffsetFit::Certified {
        let created = sk.add_convex_offset(sources.to_vec(), d)?;
        let roles = sk
            .offsets
            .iter()
            .filter_map(|offset| offset.topology.as_ref())
            .find(|topology| topology.id == created.association)
            .map(|topology| topology.roles.clone())
            .ok_or_else(|| bad(cmd, "new offset association is missing"))?;
        for (source, role) in sources.iter().zip(&roles) {
            if role.kind == solidcraft_sketch::OffsetRoleKind::Line {
                let a = sk.curve_index(&source.0).ok_or_else(|| bad(cmd, "offset source line vanished"))?;
                let b = sk.curve_index(&role.output).ok_or_else(|| bad(cmd, "offset output line vanished"))?;
                cons.push(add_c(sk, ConstraintKind::Parallel { a, b })?);
            }
        }
        return Ok(Side { distance: d, curves: created.curves, constraints: cons, association: Some(created.association), param: None });
    }
    // The arcs and lines the offset has no room for go first: the offset is of what is left
    // (#11251, #32535).
    let (kept, kept_sources) = &without_overrun_lines(sk, order, sources, closed, d);
    let is_arc = |curve: usize| sk.curves.get(curve).is_some_and(|c| matches!(c.kind, CurveKind::Arc { .. }));
    let left_out: Vec<String> = order
        .iter()
        .zip(sources)
        .filter(|((curve, _), _)| is_arc(*curve) && !kept.iter().any(|(k, _)| k == curve))
        .map(|(_, (id, _))| id.clone())
        .collect();
    let (order, sources) = (kept, kept_sources);
    let pieces: Vec<Piece> =
        order.iter().map(|(c, f)| offset_piece(sk, *c, *f, d)).collect::<Option<_>>().ok_or_else(|| bad(cmd, "the offset collapses an arc"))?;
    let n = pieces.len();
    let start_of = |p: &Piece| match p {
        Piece::Line(a, _) => *a,
        Piece::Arc(_, _, _, s, _, _) => *s,
        Piece::Free(v) => v.first().copied().unwrap_or_default(),
    };
    let end_of = |p: &Piece| match p {
        Piece::Line(_, b) => *b,
        Piece::Arc(_, _, _, _, e, _) => *e,
        Piece::Free(v) => v.last().copied().unwrap_or_default(),
    };
    // The point where source `k` ends, when source `l` starts there too.
    let touch = |k: usize, l: usize| -> Option<usize> {
        let ends = |i: usize| match sk.curves.get(order.get(i)?.0)?.kind {
            CurveKind::Line { a, b } | CurveKind::Arc { a, b, .. } => Some(if order.get(i)?.1 { (a, b) } else { (b, a) }),
            _ => None,
        };
        let (end, start) = (ends(k)?.1, ends(l)?.0);
        (sk.point(end)?.dist(sk.point(start)?) < TOL).then_some(end)
    };
    // Junction points between consecutive pieces: where the first ends, where the second
    // starts, and the point their sources touch at when a round joins them (#8107): copies
    // that no longer meet there, as the ends of a dog bone drawn inside it, are joined by an
    // arc of the offset distance about it. The offset's refresh sets them exactly.
    let joint = |k: usize, l: usize| -> Option<(Vec2, Vec2, Option<usize>)> {
        let (x, y) = (pieces.get(k)?, pieces.get(l)?);
        let (e, s0) = (end_of(x), start_of(y));
        if e.dist(s0) < TOL * 10.0 {
            return Some((e, e, None));
        }
        let guess = (e + s0) * 0.5;
        if matches!(x, Piece::Free(_)) || matches!(y, Piece::Free(_)) {
            return Some((guess, guess, None));
        }
        let mut found = intersections(&piece_shape(x), &piece_shape(y));
        if found.is_empty() {
            // At a smooth corner that is almost tangent the copies always meet, but rounding can hide
            // it: a round there would turn all the way about the corner (#38542). The offset's
            // refresh does the same.
            found = touches_by_corner(&piece_shape(x), start_of(x), (e, s0), &piece_shape(y), end_of(y), TOL * 10.0);
        }
        let meet = found.into_iter().min_by(|a, b| a.dist(guess).total_cmp(&b.dist(guess)));
        Some(match (meet, touch(k, l)) {
            (Some(p), _) => (p, p, None),
            // Tangent joints, whose copies touch where rounding hid it: no round goes between them.
            (None, Some(_)) if fit == ConvexOffsetFit::Uncertified => (guess, guess, None),
            (None, Some(t)) => (e, s0, Some(t)),
            (None, None) => (guess, guess, None),
        })
    };
    let changed = || bad(cmd, "the offset chain changed while it was built");
    let (Some(head), Some(tail)) = (pieces.first(), pieces.last()) else {
        return Err(bad(cmd, "no curves"));
    };
    let mut joints: Vec<(Vec2, Vec2, Option<usize>)> = Vec::new();
    joints.push(if closed { joint(n - 1, 0).ok_or_else(changed)? } else { (start_of(head), start_of(head), None) });
    for k in 0..n.saturating_sub(1) {
        joints.push(joint(k, k + 1).ok_or_else(changed)?);
    }
    if !closed {
        joints.push((end_of(tail), end_of(tail), None));
    }
    let infinite = sk.joined_infinite(sources.iter().map(|(id, _)| id.as_str()));
    if infinite && sources.iter().any(|(id, _)| sk.runs_back(id)) {
        return Err(bad(
            cmd,
            "a line of this offset runs back past its corners, so the next one would turn back: use a smaller distance or fewer instances",
        ));
    }
    if infinite && !closed {
        let along: Vec<Vec2> = pieces.iter().map(|p| end_of(p) - start_of(p)).collect();
        let mut at: Vec<(Vec2, Vec2)> = joints.iter().map(|j| (j.0, j.1)).collect();
        solidcraft_sketch::hold_open_ends(&along, &mut at);
        for (joint, (e, s0)) in joints.iter_mut().zip(at) {
            (joint.0, joint.1) = (e, s0);
        }
    }
    // A straight piece whose joints come out reversed (or meet) was overrun by its
    // neighbours: the offset is larger than the shape allows there. Infinite lines run on past
    // any corner: only two corners in one place leave such a line undefined.
    for (k, pc) in pieces.iter().enumerate() {
        if let Piece::Line(a, b) = pc {
            let (ja, jb) = (joints.get(k).map(|j| j.1), joints.get(if closed { (k + 1) % n } else { k + 1 }).map(|j| j.0));
            if let (Some(ja), Some(jb)) = (ja, jb)
                && if infinite { ja.dist(jb) <= TOL } else { (jb - ja).dot(*b - *a) <= TOL * a.dist(*b) }
            {
                return Err(bad(cmd, "the offset is larger than the shape allows (the offset curves would cross)"));
            }
        }
    }
    let mut pts: Vec<(usize, usize)> = Vec::with_capacity(joints.len());
    for (e, s0, round) in &joints {
        let end = sk.add_point(*e, None)?;
        pts.push((end, if round.is_some() { sk.add_point(*s0, None)? } else { end }));
    }
    for (k, pc) in pieces.iter().enumerate() {
        let (Some(pa), Some(pb)) = (pts.get(k).map(|p| p.1), pts.get(if closed { (k + 1) % n } else { k + 1 }).map(|p| p.0)) else {
            return Err(bad(cmd, "the offset chain changed while it was built"));
        };
        let orig = order.get(k).map(|(c, _)| *c).ok_or_else(|| bad(cmd, "the offset chain changed while it was built"))?;
        match pc.clone() {
            Piece::Free(v) => {
                // A fit spline through a few of the samples, ending at the joints.
                let step = (v.len() / 24).max(1);
                let mut idx = vec![pa];
                for q in v.iter().skip(step).step_by(step) {
                    if q.dist(*v.last().unwrap_or(q)) > 1e-6 {
                        idx.push(sk.add_point(*q, None)?);
                    }
                }
                idx.push(pb);
                idx.dedup();
                if idx.len() >= 2 {
                    let spline = sk.add_curve(
                        CurveKind::Spline { pts: idx, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() },
                        None,
                    )?;
                    made.push(spline);
                }
            }
            Piece::Line(..) => {
                let l = sk.add_line_pts(pa, pb, None)?;
                cons.push(add_c(sk, ConstraintKind::Parallel { a: orig, b: l })?);
                made.push(l);
            }
            Piece::Arc(ci, cc, _, _, _, ccw) => {
                let (qa, qb) = (sk.point(pa).unwrap_or_default(), sk.point(pb).unwrap_or_default());
                let a = if ccw {
                    sk.add_arc(cc, qa, qb, [Some(ci), Some(pa), Some(pb)], None)?
                } else {
                    sk.add_arc(cc, qb, qa, [Some(ci), Some(pb), Some(pa)], None)?
                };
                made.push(a);
            }
        }
    }
    // The rounds come after the copies of the sources, which keep the sources' order.
    for ((e, s0, round), (pe, ps)) in joints.iter().zip(&pts) {
        if let Some(t) = *round {
            let centre = sk.point(t).ok_or_else(changed)?;
            // Clockwise from the first copy's end to the next one's start for a copy to the left.
            made.push(if d < 0.0 {
                sk.add_arc(centre, *e, *s0, [Some(t), Some(*pe), Some(*ps)], None)?
            } else {
                sk.add_arc(centre, *s0, *e, [Some(t), Some(*ps), Some(*pe)], None)?
            });
        }
    }
    let outputs = ids_of(sk, &made);
    if pieces.iter().all(|p| !matches!(p, Piece::Free(_))) {
        sk.offsets.push(solidcraft_sketch::OffsetChain {
            sources: sources.to_vec(),
            outputs: outputs.clone(),
            distance: d,
            closed,
            free_ends: false,
            topology: None,
            left_out,
        });
        sk.refresh_offsets()?;
    }
    Ok(Side { distance: d, curves: outputs, constraints: cons, association: None, param: None })
}

/// Numbers remain millimetres for programmatic callers; expressions use design units.
fn offset_length(s: &Session, p: &Value, key: &str, positive: bool) -> Result<(f64, String)> {
    let cmd = "sketch.offset";
    let expression = match num(p, key) {
        Some(v) => format!("{v} mm"),
        None => expr(p, key)
            .ok_or_else(|| {
                bad(cmd, format!("`{key}` {}", if out_of_range(p.get(key)) { number_problem(p.get(key)) } else { "must be a length expression" }))
            })?
            .into_string(),
    };
    let expression = s.doc.with_design_unit(&expression, solidcraft_doc::expr::Kind::Length);
    let value = super::sketch::drawn_value(&s.doc, &expression, solidcraft_doc::expr::Kind::Length, s.sheet_sketching())?;
    if !value.is_finite() || value.abs() <= 1e-9 || value.abs() > solidcraft_sketch::MAX_COORD || (positive && value < 0.0) {
        return Err(bad(cmd, format!("`{key}` must be a {}length within the sketch bounds", if positive { "positive " } else { "finite nonzero " })));
    }
    Ok((value, expression))
}

/// `instances`: how many offsets stand one behind the other, each at the same distance from the
/// one before it. A number or a unitless expression; one (the offset by itself) by default.
fn offset_instances(s: &Session, p: &Value, cmd: &str) -> Result<usize> {
    let message = format!("`instances` must be a whole number from 1 to {MAX_INSTANCES}, or an expression for one");
    let count = match p.get("instances") {
        None | Some(Value::Null) => return Ok(1),
        Some(Value::Number(_)) => num(p, "instances").ok_or_else(|| bad(cmd, message.clone()))?,
        Some(_) => {
            let expression = expr(p, "instances").ok_or_else(|| bad(cmd, message.clone()))?.into_string();
            crate::cmd::features::typed_value(&s.doc, &expression, solidcraft_doc::expr::Kind::Unitless)
                .map_err(|error| bad(cmd, format!("`instances`: {error}")))?
        }
    };
    if !count.is_finite() || count.fract() != 0.0 || !(1.0..=MAX_INSTANCES as f64).contains(&count) {
        return Err(bad(cmd, message));
    }
    Ok(count as usize)
}

#[derive(Clone, Copy)]
struct OffsetOptions {
    side: Option<Vec2>,
    /// `side` is the caller's point, read against the whole chain ([`chain_side`]); off, it is
    /// a later instance's step past the first curve ([`offset_beyond`]), read off that curve.
    side_of_chain: bool,
    chain: bool,
    distance: f64,
    symmetric: bool,
    distance2: Option<f64>,
}

/// The curves Offset was given, in pick order, and the curves the groups so far have offset, picked
/// or not. A stray pick a closed chain left alone (see [`chain`]) has no offset and is not among
/// them, so a later chain may still go on along it.
struct Picks {
    all: Vec<usize>,
    taken: std::collections::HashSet<usize>,
}

impl Picks {
    /// The picks before anything is offset.
    fn new(all: &[usize]) -> Self {
        Self { all: all.to_vec(), taken: std::collections::HashSet::new() }
    }
}

/// The curves a chain from `first` may walk: only `sel`, the picks still to offset, without Chain.
/// With it, every eligible curve of the first one's kind (drawn or construction), or where picks of
/// both kinds meet, the chains [`mixed_chain`] joins, and no curve an earlier group took.
fn offset_pool(
    sk: &Sketch,
    first: usize,
    sel: &[usize],
    selection: &Picks,
    eligible: &std::collections::HashSet<String>,
    use_chain: bool,
) -> Vec<usize> {
    if !use_chain {
        return sel.to_vec();
    }
    let construction = sk.curves.get(first).is_some_and(|f| f.construction);
    // A fit spline's tangent lines double back at its ends: only a picked one is walked.
    let walked = |i: usize, c: &solidcraft_sketch::Curve| eligible.contains(&c.id) && (c.spline_handle_of.is_none() || sel.contains(&i));
    let walked = &walked;
    let of_kind = |kind: bool| (0..sk.curves.len()).filter(move |i| sk.curves.get(*i).is_some_and(|c| c.construction == kind && walked(*i, c)));
    let own = || of_kind(construction).collect();
    let finite = |c: &usize| sk.curves.get(*c).is_some_and(|c| !c.infinite);
    let other_picked = selection.all.iter().any(|c| finite(c) && sk.curves.get(*c).is_some_and(|c| c.construction != construction));
    if !other_picked || !finite(&first) {
        return own();
    }
    let pools = [false, true].map(|kind| of_kind(kind).filter(|c| finite(c)).collect::<Vec<_>>());
    // A curve is offset once: chains that would join along one an earlier group took stay apart,
    // and a chain of one kind ends before it.
    let is_taken = |c: &usize| selection.taken.contains(c);
    if let Some(joined) = mixed_chain(sk, first, &selection.all, &pools).filter(|joined| !joined.iter().any(is_taken)) {
        return joined;
    }
    let pool: Vec<usize> = own();
    if selection.taken.is_empty() {
        return pool;
    }
    let (order, _, _) = chain_with(sk, first, &pool, sel, true);
    if !order.iter().any(|(c, _)| is_taken(c)) {
        return pool;
    }
    let mut parts = order.split(|(c, _)| is_taken(c));
    parts.find(|part| part.iter().any(|(c, _)| *c == first)).map_or_else(|| vec![first], |part| part.iter().map(|(c, _)| *c).collect())
}

/// The curves of the chain through `first` where picked drawn and construction curves meet (#5569),
/// from the finite drawn curves and the finite construction curves in `pools`; `None` where the
/// chain has curves of one kind only, and is walked as without the other kind.
///
/// Each kind is chained by itself first, as [`chain`] does. Two open chains, each with a pick in it,
/// join where one drawn curve and one construction curve end at a corner. Of several construction
/// curves there, the one that is picked counts, so the radius drawn to an arc's end does not keep a
/// picked line off it. Where two drawn curves meet, as at a corner of a rectangle its diagonal ends
/// on, a construction curve would be a second way on and does not join. `selection` is every pick,
/// those offset already too.
///
/// Where three or more curves of one kind meet, the pick the chain starts from can still decide
/// which of them it goes on through, as it does without a construction curve ([`chain`]).
fn mixed_chain(sk: &Sketch, first: usize, selection: &[usize], pools: &[Vec<usize>; 2]) -> Option<Vec<usize>> {
    let groups = coincident_points(sk);
    let joint = |p: usize| groups.get(p).copied().unwrap_or(p);
    let ends = |c: usize| sk.curves.get(c).and_then(|c| c.kind.ends());
    let same = |a: usize, b: usize| joint(a) == joint(b) || sk.point(a).zip(sk.point(b)).is_some_and(|(p, q)| p.dist(q) <= ENDPOINT_JOIN);
    let meets = |c: usize, at: usize| ends(c).is_some_and(|(a, b)| same(a, at) || same(b, at));
    let picked: std::collections::HashSet<usize> = selection.iter().copied().collect();
    let [drawn, construction] = pools;
    let indices = [EndIndex::new(sk, drawn, ends, joint), EndIndex::new(sk, construction, ends, joint)];
    let at_corner = |pool: &[usize], index: &EndIndex, at: usize| -> Vec<usize> {
        index.candidates(joint(at), sk.point(at)).into_iter().filter_map(|i| pool.get(i).copied()).filter(|c| meets(*c, at)).collect()
    };
    // The one drawn curve and the one construction curve that may join at a corner.
    let pair = |at: usize| -> Option<[usize; 2]> {
        let [on_drawn, on_construction] = &indices;
        let [line] = at_corner(drawn, on_drawn, at)[..] else { return None };
        let mut helpers = at_corner(construction, on_construction, at);
        if helpers.len() > 1 {
            helpers.retain(|c| picked.contains(c));
        }
        let [helper] = helpers[..] else { return None };
        Some([line, helper])
    };
    let is_construction = |c: usize| sk.curves.get(c).is_some_and(|c| c.construction);
    // The open chain of one kind through a curve, when a pick is in it, with its two ends.
    let whole = |c: usize| -> Option<(Vec<(usize, bool)>, [usize; 2])> {
        let pool = if is_construction(c) { construction } else { drawn };
        let (order, closed, _) = chain(sk, c, pool, selection);
        let ((head, head_on), (tail, tail_on)) = (order.first().copied()?, order.last().copied()?);
        let (start, end) = (ends(head)?, ends(tail)?);
        let open = [if head_on { start.0 } else { start.1 }, if tail_on { end.1 } else { end.0 }];
        (!closed && order.iter().any(|(c, _)| picked.contains(c))).then_some((order, open))
    };
    // A construction chain that goes on along an unpicked curve, past a corner where its picked
    // curve joins a drawn chain, ends at that corner.
    let run = |c: usize| -> Option<(Vec<(usize, bool)>, [usize; 2])> {
        let (mut order, mut open) = whole(c)?;
        if !is_construction(c) {
            return Some((order, open));
        }
        let after = |(c, on): (usize, bool)| ends(c).map(|(a, b)| if on { b } else { a });
        let joins = |at: usize| pair(at).is_some_and(|[line, _]| whole(line).is_some());
        let cuts: Vec<(usize, usize)> = (0..order.len().saturating_sub(1))
            .filter_map(|k| Some((k + 1, order.get(k).copied().and_then(after)?)))
            .filter(|(_, at)| joins(*at))
            .collect();
        let here = order.iter().position(|(o, _)| *o == c)?;
        if let Some((k, at)) = cuts.iter().find(|(k, _)| *k > here) {
            order.truncate(*k);
            open[1] = *at;
        }
        if let Some((k, at)) = cuts.iter().rev().find(|(k, _)| *k <= here) {
            order.drain(..*k);
            open[0] = *at;
        }
        order.iter().any(|(c, _)| picked.contains(c)).then_some((order, open))
    };
    let (order, open) = run(first)?;
    let mut both = false;
    let mut joined: std::collections::BTreeSet<usize> = order.iter().map(|(c, _)| *c).collect();
    let cut = is_construction(first) && whole(first).is_some_and(|(all, _)| all.len() > joined.len());
    let mut corners = Vec::from(open);
    while let Some(at) = corners.pop() {
        let Some([line, helper]) = pair(at) else { continue };
        // The chain has to come to the corner by one of the two; the other is what it meets.
        let next = match (joined.contains(&line), joined.contains(&helper)) {
            (true, false) => helper,
            (false, true) => line,
            _ => continue,
        };
        if let Some((order, open)) = run(next) {
            both = true;
            joined.extend(order.iter().map(|(c, _)| *c));
            corners.extend(open);
        }
    }
    // Nowhere may a third curve of the chain meet a corner: it would be a second way on.
    let pool: Vec<usize> = joined.into_iter().collect();
    let index = EndIndex::new(sk, &pool, ends, joint);
    let clear = |c: &usize| ends(*c).is_some_and(|(a, b)| [a, b].into_iter().all(|at| at_corner(&pool, &index, at).len() <= 2));
    ((both || cut) && pool.iter().all(clear)).then_some(pool)
}

/// Whether Offset would leave the curve `id` out if it were picked next, after `picks` (curve
/// ids, in the order they were picked): the picks close a shape, and the curve only meets that
/// shape at a corner (a stray, see [`chain`]). The Offset window does not take such a curve: a
/// picked one clicked again opens the shape, and then this one can be picked. A curve of a shape
/// apart from the closed one is never left out.
pub fn offset_leaves_out(sk: &Sketch, picks: &[String], id: &str, use_chain: bool) -> bool {
    let Some(next) = sk.curve_index(id) else { return false };
    let mut pending: Vec<usize> = picks.iter().filter_map(|id| sk.curve_index(id)).collect();
    if pending.contains(&next) {
        return false;
    }
    pending.push(next);
    let mut selection = Picks::new(&pending);
    let eligible: std::collections::HashSet<String> = sk.curves.iter().map(|c| c.id.clone()).collect();
    // The groups the command offsets one after another; each takes at least its first pick. Once
    // a group takes `next`, or only `next` is left, no group leaves it out.
    while let Some(&first) = pending.first().filter(|c| **c != next && pending.contains(&next)) {
        let pool = offset_pool(sk, first, &pending, &selection, &eligible, use_chain);
        let (order, _, strays) = chain(sk, first, &pool, &pending);
        if strays.contains(&next) {
            return true;
        }
        selection.taken.extend(order.iter().map(|(c, _)| *c));
        pending.retain(|c| *c != first && !strays.contains(c) && !selection.taken.contains(c));
    }
    false
}

/// How near a line's end has to lie to the curve it is constrained onto before that curve's
/// direction there decides which way the line offsets. Farther than this, the nearest tangent
/// can belong to another part of a long curve.
const SPUR_NEAR: f64 = 1.0;

/// The direction `curve` is walked, `forward`, at the point of it nearest `at`, and how far
/// `at` is from that point. A positive offset steps to the left of this direction.
fn walk_dir_near(sk: &Sketch, curve: usize, forward: bool, at: Vec2) -> Option<(Vec2, f64)> {
    let mut pieces = sk.exact_pieces(curve);
    if pieces.is_empty() {
        return None;
    }
    if !forward {
        pieces = pieces.into_iter().rev().map(|piece| piece.reversed()).collect();
    }
    let mut best: Option<(f64, Vec2)> = None;
    for piece in &pieces {
        let t = piece.closest_param(at);
        let p = piece.point_at(t);
        let d = p.dist(at);
        if !d.is_finite() || best.as_ref().is_some_and(|(bd, _)| d >= *bd) {
            continue;
        }
        let dir = piece.derivative(t);
        let length = dir.len();
        if !length.is_finite() || length <= 1e-9 {
            continue;
        }
        best = Some((d, dir));
    }
    best.map(|(gap, dir)| (dir, gap))
}

/// Whether `host` is walked forward in the chain Offset builds for it from `selection`.
/// The walk is the one [`offset`] uses: groups in pick order, each dropped once it is taken,
/// so a curve met in the middle does not change which way the chain runs.
fn host_chain_forward(sk: &Sketch, host: usize, selection: &Picks, eligible: &std::collections::HashSet<String>, use_chain: bool) -> Option<bool> {
    let mut pending = selection.all.clone();
    let mut selection = Picks::new(&pending);
    let mut guard = 0usize;
    while let Some(&first) = pending.first() {
        guard += 1;
        if guard > 10_000 {
            return None;
        }
        let pool = offset_pool(sk, first, &pending, &selection, eligible, use_chain);
        let (order, _, strays) = chain(sk, first, &pool, &pending);
        if let Some((_, forward)) = order.iter().find(|(curve, _)| *curve == host) {
            return Some(*forward);
        }
        let before = pending.len();
        selection.taken.extend(order.iter().map(|(c, _)| *c));
        pending.retain(|curve| *curve != first && !strays.contains(curve) && !selection.taken.contains(curve));
        if pending.len() == before {
            return None;
        }
    }
    None
}

/// The signed distance for one group. A line that ends on another selected curve, held there
/// by a point-on-curve and a tangent, is not part of that curve's chain: each would otherwise
/// step to the left of its own stored direction, and the line can land on the other side of
/// the outline. The curve it ends on decides the side, including when Flip has already turned
/// `d0` round. A pair that already shares the chain is left as the walk signed it.
fn tangent_matched_distance(
    sk: &Sketch,
    order: &[(usize, bool)],
    selection: &Picks,
    eligible: &std::collections::HashSet<String>,
    use_chain: bool,
    d0: f64,
) -> f64 {
    if !use_chain || !d0.is_finite() || order.is_empty() {
        return d0;
    }
    let in_order = |curve: usize| order.iter().any(|(index, _)| *index == curve);
    let held: Vec<(usize, usize)> = sk
        .constraints
        .iter()
        .filter_map(|constraint| match constraint.kind {
            ConstraintKind::PointOnCurve { p, c } if !constraint.driven => Some((p, c)),
            _ => None,
        })
        .collect();
    let tangents: Vec<(usize, usize)> = sk
        .constraints
        .iter()
        .filter_map(|constraint| match constraint.kind {
            ConstraintKind::Tangent { a, b } if !constraint.driven => Some((a, b)),
            _ => None,
        })
        .collect();
    // (spur, walked forward, contact point, host curve)
    let mut hits: Vec<(usize, bool, usize, usize)> = Vec::new();
    for &(spur, spur_forward) in order {
        let Some((start, end)) = sk.curves.get(spur).and_then(|curve| curve.kind.ends()) else { continue };
        for contact in [start, end] {
            for &(p, host) in &held {
                if p != contact || host == spur || in_order(host) || !selection.all.contains(&host) {
                    continue;
                }
                if tangents.iter().any(|&(a, b)| (a == spur && b == host) || (a == host && b == spur)) {
                    hits.push((spur, spur_forward, contact, host));
                }
            }
        }
    }
    let mut negate: Option<bool> = None;
    for (spur, spur_forward, contact, host) in hits {
        let Some(at) = sk.point(contact).filter(|p| p.x.is_finite() && p.y.is_finite()) else { continue };
        let Some(host_forward) = host_chain_forward(sk, host, selection, eligible, use_chain) else { continue };
        let Some((host_dir, host_gap)) = walk_dir_near(sk, host, host_forward, at) else { continue };
        if host_gap > SPUR_NEAR {
            continue;
        }
        let Some((spur_dir, _)) = walk_dir_near(sk, spur, spur_forward, at) else { continue };
        // Left of a direction is that direction turned a quarter turn, so the left sides
        // disagree exactly when the walks themselves are more than a right angle apart.
        let want = host_dir.angle_between(spur_dir) > FRAC_PI_2;
        match negate {
            None => negate = Some(want),
            Some(already) if already != want => return d0,
            Some(_) => {}
        }
    }
    if negate == Some(true) { -d0 } else { d0 }
}

/// Why a circle or an arc has no offset toward its centre, and the way out (#37046): with one side
/// the other direction always has room.
fn too_small_inward(one_side: bool) -> &'static str {
    if one_side {
        ": its radius is no larger than the distance. Change Flip (or `side`) to offset it outward, or use a smaller distance"
    } else {
        ": its radius is no larger than the distance inward. Use a smaller distance, or offset it outward only"
    }
}

/// Build every side of one connected source group. The pool is frozen before any output
/// is created, so later groups cannot accidentally walk a newly created offset. The stray picks
/// a closed chain leaves alone (see [`chain`]) come back with the sides.
/// `selection` keeps every curve the command was given while groups are consumed, so a line offset
/// after the curve it ends on still sees that curve.
/// Where the chain that ends before a helper line (see [`chain`]) can't be offset, the one that goes
/// on along it is tried.
fn offset_group_or_along(
    sk: &mut Sketch,
    ids: &[String],
    selection: &Picks,
    eligible: &std::collections::HashSet<String>,
    options: OffsetOptions,
) -> Result<(Vec<Side>, Vec<String>)> {
    // Only a chain of construction curves can meet a helper line.
    let construction = ids.first().and_then(|id| sk.curve_index(id)).and_then(|c| sk.curves.get(c)).is_some_and(|c| c.construction);
    if !(options.chain && construction) {
        return offset_group(sk, ids, selection, eligible, options, false);
    }
    let mut tried = sk.clone();
    match offset_group(&mut tried, ids, selection, eligible, options, false) {
        Ok(made) => {
            *sk = tried;
            Ok(made)
        }
        Err(refused) => offset_group(sk, ids, selection, eligible, options, true).map_err(|_| refused),
    }
}

/// One try of [`offset_group_or_along`]: the chain ends before a helper line, or with `helpers` goes on along it.
fn offset_group(
    sk: &mut Sketch,
    ids: &[String],
    selection: &Picks,
    eligible: &std::collections::HashSet<String>,
    options: OffsetOptions,
    helpers: bool,
) -> Result<(Vec<Side>, Vec<String>)> {
    let OffsetOptions { side, side_of_chain, chain: use_chain, distance: d0, symmetric, distance2 } = options;
    let cmd = "sketch.offset";
    sk.refresh_offsets()?;
    let sel: Vec<usize> = ids.iter().map(|i| sk.curve_index(i).ok_or_else(|| bad(cmd, format!("unknown curve `{i}`")))).collect::<Result<_>>()?;
    let first = *sel.first().ok_or_else(|| bad(cmd, "no curves"))?;
    if sk.offsets.iter().filter_map(|offset| offset.topology.as_ref()).any(|topology| {
        topology.roles.iter().any(|role| role.retired) && topology.roles.iter().any(|role| !role.retired && ids.contains(&role.output))
    }) {
        return Err(bad(
            cmd,
            "offsets of a boundary with retired corner arcs are not supported yet; break its offset association to use the current fixed topology",
        ));
    }
    let mut sides: Vec<Side> = Vec::new();
    // Circles offset on their own, concentrically. Both sides are then a smaller circle and
    // a larger one; the one toward the centre still has to have a size.
    if let Some(CurveKind::Circle { c, r }) = sk.curves.get(first).map(|c| c.kind.clone()) {
        let cc = sk.point(c).unwrap_or_default();
        let source = sk.curves.get(first).map(|c| c.id.clone()).ok_or_else(|| bad(cmd, "offset source circle vanished"))?;
        let grow = match side {
            Some(q) => q.dist(cc) > r,
            None => d0 < 0.0,
        };
        let radii: Vec<f64> = match (symmetric, distance2) {
            (true, _) => vec![r - d0.abs(), r + d0.abs()],
            (_, Some(second)) if grow => vec![r + d0.abs(), r - second],
            (_, Some(second)) => vec![r - d0.abs(), r + second],
            _ if grow => vec![r + d0.abs()],
            _ => vec![r - d0.abs()],
        };
        let one_side = radii.len() == 1;
        for nr in radii {
            if nr <= 1e-9 {
                return Err(bad(cmd, format!("the offset circle would have no size{}", too_small_inward(one_side))));
            }
            let ci = sk.add_circle(cc, nr, Some(c), None)?;
            let outputs = ids_of(sk, &[ci]);
            sk.offsets.push(solidcraft_sketch::OffsetChain {
                sources: vec![(source.clone(), true)],
                outputs: outputs.clone(),
                distance: r - nr,
                closed: true,
                free_ends: false,
                topology: None,
                left_out: Vec::new(),
            });
            sides.push(Side { distance: r - nr, curves: outputs, constraints: Vec::new(), association: None, param: None });
        }
        return Ok((sides, Vec::new()));
    }
    // The chain is walked once, before anything is created: a second side has to follow the
    // same source curves, not a pool the first side has already added its output to.
    let pool = offset_pool(sk, first, &sel, selection, eligible, use_chain);
    // Side: toward `side`, else the sign. A positive distance offsets to the left of the walk.
    // A line or an arc says directly which side `side` is on (the half-plane; inside or outside
    // the circle, as for a circle above), so neither rounding of a tiny step nor an arc too small
    // for the distance can turn it round; other curves compare both offsets' distance to it.
    let (order, closed, strays) = chain_with(sk, first, &pool, &sel, helpers);
    let strays: Vec<String> = strays.iter().filter_map(|i| sk.curves.get(*i).map(|c| c.id.clone())).collect();
    let d = match side {
        Some(q) => {
            // An arc's own circle only says which side of the whole chain `q` is on when the
            // arc is alone: a fillet's circle is small, and a point in the middle of the
            // outline is outside it though on the arc's inner side (#18606). A chain of lines
            // and arcs answers for itself ([`chain_side`]); other chains ask the first curve.
            let chained = if side_of_chain && order.len() > 1 { chain_side(sk, &order, closed, q) } else { None };
            let forward = order.iter().find(|x| x.0 == first).is_none_or(|x| x.1);
            let left = chained.or_else(|| match sk.curves.get(first).map(|c| c.kind.clone()) {
                Some(CurveKind::Line { a, b }) => {
                    let (a, b) = (sk.point(a).unwrap_or_default(), sk.point(b).unwrap_or_default());
                    let (from, along) = if forward { (a, b - a) } else { (b, a - b) };
                    Some(along.x * (q - from).y - along.y * (q - from).x >= 0.0)
                }
                Some(CurveKind::Arc { c, a, .. }) => {
                    let (c, a) = (sk.point(c).unwrap_or_default(), sk.point(a).unwrap_or_default());
                    // Followed forward an arc turns anticlockwise, its centre on the left.
                    Some((q.dist(c) <= c.dist(a)) == forward)
                }
                _ => None,
            });
            let toward = left.unwrap_or_else(|| {
                let dist = |dd: f64| offset_piece(sk, first, forward, dd).map(|pc| piece_dist(&pc, q)).unwrap_or(f64::MAX);
                dist(d0.abs()) <= dist(-d0.abs())
            });
            if toward { d0.abs() } else { -d0.abs() }
        }
        None => tangent_matched_distance(sk, &order, selection, eligible, use_chain, d0),
    };
    let runs = offset_runs(d, symmetric, distance2);
    if order.iter().any(|(i, _)| sk.shape(*i).is_none()) {
        // A smooth free-form entity is offset from exact pieces. One curve gets a linked
        // offset where its plain offset is smooth and simple; otherwise (a fold or a
        // crossing to trim, or a chain with corners) the offset is the trimmed parallel
        // boundary, rounded at outer corners. A trimmed offset is kept with the sources it
        // was made from, so the distance that drives it rebuilds it when it changes (#12294).
        let unlinked = |sk: &Sketch, dd: f64, curves: &[usize]| Side {
            distance: dd,
            curves: ids_of(sk, curves),
            constraints: Vec::new(),
            association: None,
            param: None,
        };
        for dd in runs {
            let side = match order.as_slice() {
                [(source, forward)] => match sk.offset_freeform(*source, *forward, dd)? {
                    solidcraft_sketch::FreeformOffsetOutput::Linked(output) => {
                        Side { distance: dd, curves: ids_of(sk, &[output]), constraints: Vec::new(), association: None, param: None }
                    }
                    solidcraft_sketch::FreeformOffsetOutput::Unlinked(curves) => {
                        sk.record_freeform_chain_offset(&[(*source, *forward)], &curves, dd)?;
                        unlinked(sk, dd, &curves)
                    }
                },
                _ => {
                    let curves = sk.offset_freeform_chain(&order, dd)?;
                    sk.record_freeform_chain_offset(&order, &curves, dd)?;
                    unlinked(sk, dd, &curves)
                }
            };
            sides.push(side);
        }
        return Ok((sides, strays));
    }
    let sources = order
        .iter()
        .map(|(index, forward)| {
            sk.curves.get(*index).map(|curve| (curve.id.clone(), *forward)).ok_or_else(|| bad(cmd, "offset chain source vanished"))
        })
        .collect::<Result<Vec<_>>>()?;
    if let ([(arc, forward)], [d]) = (order.as_slice(), runs.as_slice())
        && sk.curves.get(*arc).is_some_and(|c| matches!(c.kind, CurveKind::Arc { .. }))
        && offset_piece(sk, *arc, *forward, *d).is_none()
    {
        return Err(bad(cmd, format!("the offset collapses an arc{}", too_small_inward(true))));
    }
    for dd in runs {
        sides.push(offset_side(sk, cmd, &order, &sources, closed, dd)?);
    }
    // Every curve of the walk is spoken for, a short line or an arc the offset left out too (#32535, #11251): the
    // offset keeps only the curves it copied as its sources, and a left-out one that was picked
    // would otherwise count as a pick nothing offset.
    let mut strays = strays;
    strays.extend(sources.into_iter().map(|(id, _)| id).filter(|id| ids.contains(id)));
    Ok((sides, strays))
}

/// One rung of an offset ladder: the offsets of `ids`, with the infinite flag carried over from
/// infinite sources (#1359) and a driving dimension on each side that is linked to its source.
/// `names` is the parameter each side is driven by, in side order, falling back to the first for
/// a side the rung before it had none for. The sources the rung consumed come back with it, and after
/// them the stray picks a closed chain left alone.
fn offset_rung(
    sk: &mut Sketch,
    cmd: &str,
    ids: &[String],
    selection: &Picks,
    eligible: &std::collections::HashSet<String>,
    options: OffsetOptions,
    names: &[String],
) -> Result<(Vec<Side>, Vec<String>, Vec<String>)> {
    let (mut group, strays) = offset_group_or_along(sk, ids, selection, eligible, options)?;
    let output = group.first().and_then(|side| side.curves.first()).ok_or_else(|| bad(cmd, "offset produced no curves"))?;
    let sources = sk
        .offsets
        .iter()
        .find(|o| o.owns_output(output))
        .map(|o| o.sources.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>())
        .or_else(|| sk.freeform_offsets.iter().find(|o| o.output == *output).map(|o| vec![o.source.clone()]))
        .or_else(|| {
            sk.freeform_chain_offsets
                .iter()
                .find(|o| o.outputs.iter().any(|id| id == output))
                .map(|o| o.sources.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>())
        })
        .ok_or_else(|| bad(cmd, "offset association is missing"))?;
    // An offset of infinite lines is infinite lines too (#1359).
    let infinite = sources.iter().all(|id| sk.curve_index(id).and_then(|c| sk.curves.get(c)).is_some_and(|c| c.infinite));
    if infinite {
        for id in group.iter().flat_map(|side| side.curves.iter()) {
            if let Some(cu) = sk.curve_index(id).and_then(|c| sk.curves.get_mut(c))
                && matches!(cu.kind, CurveKind::Line { .. })
            {
                cu.infinite = true;
                cu.construction = true;
            }
        }
    }
    for (index, side) in group.iter_mut().enumerate() {
        let name = names.get(index).or_else(|| names.first()).ok_or_else(|| bad(cmd, "offset has no driving dimension"))?;
        let output = side.curves.first().ok_or_else(|| bad(cmd, "offset produced no curves"))?;
        side.constraints.push(sk.add_constraint(
            ConstraintKind::OffsetDistance { output: output.clone(), value: side.distance.abs(), reverse: side.distance < 0.0 },
            Some(name.clone()),
        )?);
        side.param = Some(name.clone());
    }
    Ok((group, sources, strays))
}

/// Where the next instance of an offset belongs: one more step the way the rung already went.
/// The rung's own normal-distance annotation knows that, since its ends are the middle of its
/// first source curve and the point one signed distance away on the rung itself; the same step
/// again lands one distance past the rung. The side is taken from the geometry this way rather
/// than from the sign again, because an output's stored ends need not run the way the chain
/// through them is walked, and a reversed walk reads the same sign as the other side. A trimmed
/// offset has no annotation and is ordinary geometry: `None` leaves the sign to speak for it.
fn offset_beyond(sk: &Sketch, rung: &[String]) -> Option<Vec2> {
    // A circle offsets concentrically: there is no chain to walk and so no walk direction to
    // mistake, and its own side is read as "outside the current radius". A step past a ring
    // smaller than the distance lands beyond the centre, which reads as outside and would turn
    // an inward ladder round into a growing one instead of letting it run out of room. Its
    // signed distance already says which way, so leave the side to it.
    let index = sk.curve_index(rung.first()?)?;
    let kind = &sk.curves.get(index)?.kind;
    if matches!(kind, CurveKind::Circle { .. }) {
        return None;
    }
    let (from, to) = sk.offset_dimension_points(rung.first()?)?;
    if from.dist(to) <= TOL {
        return None;
    }
    let step = to - from;
    // An arc's side is inside or outside its circle, and the same trap as the ring's waits
    // there: a whole step toward the centre past an arc smaller than the distance lands beyond
    // the centre and reads as outside, so the ladder turned round onto an earlier instance.
    // Stop halfway to the centre instead, still inside, and let the arc run out of room.
    if let CurveKind::Arc { c, .. } = *kind
        && let Some(centre) = sk.points.get(c).map(|p| p.pos)
    {
        let r = to.dist(centre);
        if step.dot(centre - to) > 0.0 && step.len() >= r * 0.5 {
            return Some(to + step.normalized()? * (r * 0.5));
        }
    }
    Some(to + step)
}

/// What one side of a rung leaves for the next: the curves to offset again, its own signed
/// distance, and the dimension its whole ladder is driven by.
fn offset_leaves(side: &Side, fallback: &str) -> (Vec<String>, f64, String) {
    (side.curves.clone(), side.distance, side.param.clone().unwrap_or_else(|| fallback.to_string()))
}

/// Every offset of one connected source group: the first rung at the distances asked for, then
/// one more rung per extra instance, each offsetting the rung before it the same way and the
/// same distance again, so instance n stands n distances from the curves picked. Each side comes
/// back paired with the instance it belongs to, and the first rung's sources and strays come with
/// them, so the caller can take those out of the selection it is still working through.
fn offset_ladder(
    sk: &mut Sketch,
    cmd: &str,
    ids: &[String],
    selection: &Picks,
    eligible: &std::collections::HashSet<String>,
    options: OffsetOptions,
    instances: usize,
    names: &[String],
) -> Result<(Vec<(usize, Side)>, Vec<String>, Vec<String>)> {
    let primary = names.first().cloned().ok_or_else(|| bad(cmd, "offset has no driving dimension"))?;
    let (first, sources, strays) = offset_rung(sk, cmd, ids, selection, eligible, options, names)?;
    let mut rung: Vec<(Vec<String>, f64, String)> = first.iter().map(|side| offset_leaves(side, &primary)).collect();
    let mut sides: Vec<(usize, Side)> = first.into_iter().map(|side| (1, side)).collect();
    for instance in 2..=instances {
        let mut next = Vec::new();
        for (curves, distance, name) in &rung {
            // One side at a time from here: the side this rung follows is the whole of its
            // direction, so `side`, `symmetric` and `distance2` had their say in the first rung.
            let beyond = offset_beyond(sk, curves);
            let step = OffsetOptions { side: beyond, side_of_chain: false, chain: false, distance: *distance, symmetric: false, distance2: None };
            // Which instance ran out of room is the whole of the answer, so the refusal names it
            // in front of the reason, rather than wrapping one "invalid parameters" in another.
            let (made, _, _) = offset_rung(sk, cmd, curves, selection, eligible, step, std::slice::from_ref(name)).map_err(|error| {
                let reason = match &error {
                    crate::EngineError::BadParams { msg, .. } => msg.clone(),
                    other => other.to_string(),
                };
                bad(cmd, format!("instance {instance} of {instances}: {reason}"))
            })?;
            next.extend(made.iter().map(|side| offset_leaves(side, name)));
            sides.extend(made.into_iter().map(|side| (instance, side)));
        }
        rung = next;
    }
    Ok((sides, sources, strays))
}

/// The curves that close an offset's ends, and the constraints that hold them there.
#[derive(Default)]
struct Caps {
    curves: Vec<usize>,
    constraints: Vec<String>,
}

/// The two free ends of the open chain `ids` form, each as its curve and end point. `None` for a
/// closed chain, a circle or an infinite line. Ends join as in [`chain`]: at one point or at most
/// [`ENDPOINT_JOIN`] apart.
fn chain_ends(sk: &Sketch, ids: &[String]) -> Option<[(usize, usize); 2]> {
    let mut all = Vec::new();
    // A picked curve can be listed twice.
    for id in ids.iter().collect::<std::collections::BTreeSet<_>>() {
        let c = sk.curve_index(id)?;
        let curve = sk.curves.get(c)?;
        if curve.infinite {
            return None;
        }
        // A closed curve among them has no ends of its own.
        if let Some((a, b)) = curve.kind.ends() {
            all.extend([(c, a, sk.point(a)?), (c, b, sk.point(b)?)]);
        }
    }
    let free = |i: usize, q: Vec2| !all.iter().enumerate().any(|(k, (_, _, other))| k != i && other.dist(q) <= ENDPOINT_JOIN);
    let mut ends = all.iter().enumerate().filter(|(i, (_, _, q))| free(*i, *q)).map(|(_, (c, p, _))| (*c, *p));
    let found = [ends.next()?, ends.next()?];
    ends.next().is_none().then_some(found)
}

/// Close both ends of one open chain: each end of `outer`'s one side to the chain's own end, or
/// the ends of its two sides to each other. `outer` holds each side's curves and how far they
/// stand from the chain.
fn close_offset_ends(sk: &mut Sketch, cmd: &str, sources: &[String], outer: &[(Vec<String>, f64)], ends: OffsetEnds, caps: &mut Caps) -> Result<()> {
    let Some(from) = chain_ends(sk, sources) else { return Ok(()) };
    let short =
        || bad(cmd, "the offset does not reach both ends of the curves, so they can't be closed: use a smaller distance, or leave the ends open");
    let at = |sk: &Sketch, p: usize| sk.point(p).ok_or_else(short);
    let mut joined = [Vec::new(), Vec::new()];
    for (curves, distance) in outer {
        let [mut a, mut b] = chain_ends(sk, curves).ok_or_else(short)?;
        // How far a pair of ends is from standing straight across from the chain's.
        let miss = |sk: &Sketch, x: usize, y: usize| -> Result<f64> {
            let off = |p: usize, q: usize| Ok::<_, crate::EngineError>((at(sk, p)?.dist(at(sk, q)?) - distance).abs());
            Ok(off(from[0].1, x)?.max(off(from[1].1, y)?))
        };
        if miss(sk, b.1, a.1)? < miss(sk, a.1, b.1)? {
            (a, b) = (b, a);
        }
        if miss(sk, a.1, b.1)? > (distance * 1e-4).max(TOL * 10.0) {
            return Err(short());
        }
        joined[0].push(a);
        joined[1].push(b);
    }
    for (own, mut pair) in from.into_iter().zip(joined) {
        if pair.len() == 1 {
            pair.push(own);
        }
        let [(curve, p), (facing, q)] = pair[..] else { return Err(short()) };
        let (a, b) = (at(sk, p)?, at(sk, q)?);
        if ends == OffsetEnds::Line {
            caps.curves.push(sk.add_line_pts(p, q, None)?);
            continue;
        }
        // The half circle goes round on the side the chain does not come from.
        let shown = sk.polyline(own.0);
        let end = at(sk, own.1)?;
        let inside = match (shown.first(), shown.last()) {
            (Some(first), Some(last)) if first.dist(end) <= last.dist(end) => shown.get(1),
            _ => shown.len().checked_sub(2).and_then(|i| shown.get(i)),
        };
        let left = cad_geom::polyline::segment_side(*inside.ok_or_else(short)?, a, b) > 0.0;
        let centre = a.lerp(b, 0.5);
        let arc =
            if left { sk.add_arc(centre, a, b, [None, Some(p), Some(q)], None)? } else { sk.add_arc(centre, b, a, [None, Some(q), Some(p)], None)? };
        caps.curves.push(arc);
        // Its ends are the offset's; the tangency holds its centre halfway between them.
        caps.constraints.push(add_c(sk, ConstraintKind::Tangent { a: curve, b: arc })?);
        // An offset's free end could slide past the end it faces and leave a kink there: the
        // tangency at that end too keeps the arc a half circle, and the two ends together. An
        // offset that places its ends itself (always so for a spline) needs none.
        if sk.offset_pinned_point_curve(p).is_none() {
            caps.constraints.push(add_c(sk, ConstraintKind::Tangent { a: facing, b: arc })?);
        }
    }
    Ok(())
}

fn unknown_curve_error(doc: &solidcraft_doc::Document, cmd: &str, id: &str) -> crate::EngineError {
    let mut others: Vec<&str> = doc
        .features
        .iter()
        .filter_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::Sketch { sketch, .. } if sketch.curve_index(id).is_some() => Some(f.name.as_str()),
            _ => None,
        })
        .collect();
    others.truncate(3);
    match others.as_slice() {
        [] => bad(cmd, format!("unknown curve `{id}`")),
        [one] => {
            bad(cmd, format!("unknown curve `{id}` in the sketch being edited (belongs to `{one}`; edit that sketch or project the curve first)"))
        }
        many => {
            let names = many.iter().map(|name| format!("`{name}`")).collect::<Vec<_>>().join(", ");
            bad(cmd, format!("unknown curve `{id}` in the sketch being edited (found in {names}; edit that sketch or project the curve first)"))
        }
    }
}

fn offset(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.offset";
    let ids = string_list(cmd, p, "curves")?;
    if ids.is_empty() || ids.len() > MAX_OFFSET_CURVES {
        return Err(bad(cmd, format!("`curves` must list 1…{MAX_OFFSET_CURVES} curves")));
    }
    let (value, expression) = offset_length(s, p, "distance", false)?;
    let expression = if value > 0.0 { expression } else { format!("-({})", solidcraft_doc::expr::without_formula_marker(&expression)) };
    let d0 = if bool_(p, "flip").unwrap_or(false) { -value } else { value };
    let side = p.get("side").and_then(vec2);
    let use_chain = optional_flag(p, "chain", true, cmd)?;
    // Both sides at once: `symmetric` is
    // one distance applied each way, `distance2` is an independent distance the other way.
    let symmetric = match str_(p, "direction").map(str::to_ascii_lowercase).as_deref() {
        None | Some("positive") | Some("one_side") => bool_(p, "symmetric").unwrap_or(false),
        Some("symmetric") => true,
        Some("negative" | "reverse" | "flip") => {
            return Err(bad(cmd, "an offset has no negative direction: give a negative `distance`, or a `side` to offset toward"));
        }
        Some(other) => return Err(bad(cmd, format!("unknown direction `{other}` (one_side, symmetric)"))),
    };
    let second = if p.get("distance2").is_some() { Some(offset_length(s, p, "distance2", true)?) } else { None };
    let distance2 = second.as_ref().map(|(value, _)| *value);
    let expression2 = second.map(|(_, expression)| expression);
    if symmetric && distance2.is_some() {
        return Err(bad(cmd, "give `distance2` or `symmetric`, not both"));
    }
    if symmetric && side.is_some() {
        return Err(bad(cmd, "`symmetric` offsets both sides, so `side` has no side left to pick: drop one of them"));
    }
    let instances = offset_instances(s, p, cmd)?;
    let ends = OffsetEnds::read(p).map_err(|why| bad(cmd, why))?.unwrap_or_default();
    for key in ["param", "param2"] {
        if p.get(key).is_some_and(|value| !value.is_null() && !value.is_string()) {
            return Err(bad(cmd, format!("`{key}` must be a parameter name (a string)")));
        }
    }
    let name = str_(p, "param");
    let name2 = str_(p, "param2");
    if name2.is_some() && expression2.is_none() {
        return Err(bad(cmd, "`param2` names the dimension of the second side: give `distance2` too"));
    }
    if name.is_some() && name == name2 {
        return Err(bad(cmd, "`param` and `param2` must be different names"));
    }
    let live_driven = measured_now(s);
    let ((sides, caps, param, param2), info) = edit(s, p, cmd, true, |sk, doc| {
        super::sketch_group::refuse_members(sk, &ids, cmd)?;
        sk.refresh_offsets()?;
        for id in &ids {
            if sk.curve_index(id).is_none() {
                return Err(unknown_curve_error(doc, cmd, id));
            }
        }
        let rep = solve_current(sk, doc, live_driven.as_ref())?;
        if !rep.keeps_orientation() {
            return Err(bad(cmd, unsolved(&rep, "solve the existing sketch constraints before offsetting")));
        }
        sk.refresh_offsets()?;
        let eligible = sk.curves.iter().map(|c| c.id.clone()).collect::<std::collections::HashSet<_>>();
        let mut make = |name: Option<&str>, e: &str| match name {
            Some(name) => doc.new_named_model_param(name, e, &super::sketch::drawn_unit(doc, e)).map_err(|error| bad(cmd, format!("param: {error}"))),
            None => doc.new_model_param(e, &super::sketch::drawn_unit(doc, e)).map_err(|error| bad(cmd, format!("param: {error}"))),
        };
        // A chosen name is made before a generated one, so `param2: "d1"` is not taken by the
        // `d1` generated for an unnamed first side.
        let (param, param2) = if name.is_none() && name2.is_some() {
            let param2 = expression2.as_ref().map(|e| make(name2, e)).transpose()?;
            (make(name, &expression)?, param2)
        } else {
            let param = make(name, &expression)?;
            (param, expression2.as_ref().map(|e| make(name2, e)).transpose()?)
        };
        let made: Vec<String> = std::iter::once(param.clone()).chain(param2.clone()).collect();
        let first_offset = sk.offsets.len();
        let picks: Vec<usize> =
            ids.iter().map(|id| sk.curve_index(id).ok_or_else(|| bad(cmd, format!("unknown curve `{id}`")))).collect::<Result<_>>()?;
        let mut selection = Picks::new(&picks);
        let mut pending = ids.clone();
        let mut sides = Vec::new();
        let mut chains = 0;
        let mut open_chains = Vec::new();
        while !pending.is_empty() {
            if chains == MAX_OFFSET_CHAINS {
                return Err(bad(cmd, format!("`curves` form more than {MAX_OFFSET_CHAINS} separate chains; offset them in smaller groups")));
            }
            chains += 1;
            let options = OffsetOptions { side, side_of_chain: true, chain: use_chain, distance: d0, symmetric, distance2 };
            let (group, sources, strays) = offset_ladder(sk, cmd, &pending, &selection, &eligible, options, instances, &made)?;
            let before = pending.len();
            // Strays are used up with the sources, so they are not offset on their own.
            pending.retain(|id| !sources.contains(id) && !strays.contains(id));
            selection.taken.extend(sources.iter().filter_map(|id| sk.curve_index(id)));
            if pending.len() == before {
                return Err(bad(cmd, "offset did not consume its source selection"));
            }
            if ends != OffsetEnds::Open {
                let outer = group.iter().filter(|(instance, _)| *instance == instances);
                open_chains.push((sources, outer.map(|(n, side)| (side.curves.clone(), side.distance.abs() * *n as f64)).collect::<Vec<_>>()));
            }
            sides.extend(group);
        }
        if bool_(p, "free_ends").unwrap_or(false) {
            for offset in sk.offsets.iter_mut().skip(first_offset) {
                offset.free_ends = !offset.closed;
            }
        }
        // The line that only touches its neighbour in the middle is snapped onto that
        // neighbour's offset here, once both exist, whichever was built first.
        sk.refresh_offsets()?;
        // The ends are closed last, where the offsets are final (#14925).
        let mut caps = Caps::default();
        for (sources, outer) in &open_chains {
            close_offset_ends(sk, cmd, sources, outer, ends, &mut caps)?;
        }
        if ends != OffsetEnds::Open && caps.curves.is_empty() {
            return Err(bad(cmd, "a closed outline has no ends to close: leave the ends open"));
        }
        mark_construction(sk, &caps.curves, p);
        let caps = (ids_of(sk, &caps.curves), caps.constraints);
        // Construction offsets (#29333). A rebuild keeps a live output's line type. An output
        // with no curve yet (a corner arc a smaller distance brings back) takes its role's
        // flags, so the roles of these offsets are construction too.
        let made: std::collections::HashSet<&String> = sides.iter().flat_map(|(_, side)| side.curves.iter()).collect();
        let outputs: Vec<usize> = made.iter().filter_map(|id| sk.curve_index(id)).collect();
        mark_construction(sk, &outputs, p);
        if bool_(p, "construction").unwrap_or(false) {
            for topology in sk.offsets.iter_mut().filter_map(|record| record.topology.as_mut()) {
                if topology.roles.iter().any(|role| made.contains(&role.output)) {
                    for role in &mut topology.roles {
                        role.flags.construction = true;
                    }
                }
            }
        }
        // Parameters made for distances that only trimmed (unlinked) offsets used drive nothing.
        let used = |name: &String| sides.iter().any(|(_, side): &(usize, Side)| side.param.as_ref() == Some(name));
        let param = used(&param).then_some(param);
        let param2 = param2.filter(|name| used(name));
        doc.params.retain(|p| !made.contains(&p.name) || param.as_ref() == Some(&p.name) || param2.as_ref() == Some(&p.name));
        Ok((sides, caps, param, param2))
    })?;
    let (ends, held) = caps;
    let curves: Vec<String> = sides.iter().flat_map(|(_, side)| side.curves.iter()).chain(&ends).cloned().collect();
    let constraints: Vec<String> = sides.iter().flat_map(|(_, side)| side.constraints.iter()).chain(&held).cloned().collect();
    let each: Vec<OffsetSide> = sides
        .iter()
        .map(|(instance, side)| OffsetSide {
            distance: side.distance,
            curves: side.curves.clone(),
            param: side.param.clone(),
            instance: *instance,
            association: side.association.clone(),
        })
        .collect();
    // One side keeps the single `association` it always returned. Two sides, or an instance
    // behind another, have one each in `sides`, so there is no single association left to name.
    let association = match sides.as_slice() {
        [(_, only)] => only.association.clone(),
        _ => None,
    };
    reply(
        cmd,
        OffsetResult {
            curves,
            ends,
            constraints,
            sketch: info,
            sides: each,
            param,
            instances,
            param2,
            association,
            created: None,
            param_warnings: Vec::new(),
        },
    )
}

fn break_offset(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.offset.break";
    let sketch = sketch_store::target(s, p, cmd)?;
    let live_driven = measured_now(s);
    let (out, info) = edit(s, p, cmd, true, |sk, doc| {
        let output = str_(p, "curve").ok_or_else(|| bad(cmd, "`curve` must name an offset output"))?;
        let record = sk.freeform_offsets.iter().position(|record| record.output == output);
        let topology = sk
            .offsets
            .iter()
            .filter_map(|record| record.topology.as_ref())
            .any(|record| record.id == output || record.roles.iter().any(|role| role.output == output));
        let analytic = sk.offsets.iter().any(|o| o.outputs.iter().any(|id| id == output));
        let chain = sk.freeform_chain_offsets.iter().position(|record| record.outputs.iter().any(|id| id == output));
        if record.is_none() && !topology && !analytic && chain.is_none() {
            return Err(bad(cmd, "curve is not an offset output"));
        }
        // A parameter edit may have changed the evaluated source without
        // rewriting the stored fit points. Break must freeze the displayed,
        // current dimensioned geometry, rather than its stale stored predecessor.
        let rep = solve_current(sk, doc, live_driven.as_ref())?;
        if !rep.keeps_orientation() {
            return Err(bad(cmd, unsolved(&rep, "cannot break an offset with conflicting dimensions")));
        }
        sketch_store::checked(sk)?;
        if let Some(association) = sk
            .offsets
            .iter()
            .filter_map(|record| record.topology.as_ref())
            .find(|record| record.id == output || record.roles.iter().any(|role| role.output == output))
            .map(|record| record.id.clone())
        {
            freeze_offset_profiles(doc, sketch, sk, &association, cmd)?;
        }
        if let Some(curves) = sk.break_offset_topology(output)? {
            return Ok((output.to_string(), Some(curves)));
        }
        let ordinary = sk.offsets.iter().position(|o| o.topology.is_none() && o.outputs.iter().any(|id| id == output));
        if let Some(index) = ordinary {
            let outputs = break_ordinary_offset(sk, index, cmd)?;
            return Ok((output.to_string(), Some(outputs)));
        }
        if let Some(index) = chain {
            // A trimmed chain offset: its curves stay as ordinary geometry, with their points
            // free to edit, and the dimension that drove them goes.
            let record = sk.freeform_chain_offsets.remove(index);
            sk.constraints.retain(|c| !matches!(&c.kind, ConstraintKind::OffsetDistance { output, .. } if record.outputs.contains(output)));
            for id in &record.outputs {
                if let Some(curve) = sk.curve_index(id).and_then(|i| sk.curves.get(i)) {
                    let points = curve.kind.point_ids();
                    for i in points {
                        if let Some(p) = sk.points.get_mut(i) {
                            p.fixed = false;
                        }
                    }
                }
            }
            return Ok((output.to_string(), Some(record.outputs)));
        }
        let record = record.ok_or_else(|| bad(cmd, "offset association changed while materializing its current geometry"))?;
        sk.constraints.retain(|c| !matches!(&c.kind, ConstraintKind::OffsetDistance { output: id, .. } if id == output));
        let ci = sk.curve_index(output).ok_or_else(|| bad(cmd, "missing offset output"))?;
        let indices = sk.curves[ci].kind.point_ids();
        sk.freeform_offsets.remove(record);
        for i in indices {
            if let Some(point) = sk.points.get_mut(i) {
                point.fixed = false;
            }
        }
        Ok((output.to_string(), None))
    })?;
    s.doc_mut().prune_model_params();
    reply(cmd, OffsetBreakResult { curve: out.0, sketch: info, curves: out.1, param_warnings: Vec::new() })
}

/// A broken logical boundary becomes ordinary geometry. Keep downstream features
/// on that exact current boundary while other associations retain their full roles.
fn freeze_offset_profiles(doc: &mut solidcraft_doc::Document, sketch: u64, boundary: &Sketch, association: &str, cmd: &str) -> Result<()> {
    let mut groups = std::collections::BTreeMap::new();
    let mut work = 0usize;
    for offset in &boundary.offsets {
        let Some(topology) = &offset.topology else { continue };
        work = work.saturating_add(topology.roles.len());
        if groups.len() >= 128 || topology.roles.len() > 512 || work > 1_000_000 {
            return Err(bad(cmd, "too many offset roles to freeze safely"));
        }
        let reserved = topology.roles.iter().map(|role| role.output.clone()).collect::<Vec<_>>();
        if groups.insert(topology.id.clone(), (offset.outputs.clone(), reserved)).is_some() {
            return Err(bad(cmd, "ambiguous offset association identity"));
        }
    }
    let (active, reserved) = groups.get(association).ok_or_else(|| bad(cmd, "offset association disappeared before freezing"))?;
    let mut reserved_sorted = reserved.clone();
    reserved_sorted.sort();
    for feature in &mut doc.features {
        let mut selections = Vec::new();
        for (source, selection) in feature.kind.profile_sels_mut() {
            if source != sketch {
                continue;
            }
            match selection {
                // Each pick of a mixed list is frozen as it would be alone in a list.
                ProfileSel::Mixed { picks } => selections.extend(picks.iter_mut()),
                selection => selections.push(selection),
            }
        }
        for selection in selections {
            match selection {
                ProfileSel::OffsetBoundaries { associations } if associations.iter().any(|id| id == association) => {
                    let mut loops = Vec::with_capacity(associations.len());
                    for id in associations.iter() {
                        let (current, all_roles) = groups.get(id).ok_or_else(|| bad(cmd, format!("cannot freeze missing offset boundary `{id}`")))?;
                        let roles = if id == association { current } else { all_roles };
                        work = work.saturating_add(roles.len());
                        if work > 1_000_000 {
                            return Err(bad(cmd, "too many downstream offset references to freeze safely"));
                        }
                        loops.push(roles.clone());
                    }
                    *selection = ProfileSel::Curves { loops, sides: Vec::new(), holes: Vec::new(), beside: Vec::new() };
                }
                ProfileSel::Curves { loops, sides, .. } => {
                    for (k, ids) in loops.iter_mut().enumerate() {
                        work = work.saturating_add(ids.len());
                        if work > 1_000_000 {
                            return Err(bad(cmd, "too many downstream curve references to freeze safely"));
                        }
                        if ids.len() == reserved_sorted.len() {
                            let mut sorted = ids.clone();
                            sorted.sort();
                            if sorted == reserved_sorted {
                                *ids = active.clone();
                                // This loop's saved sides name the old roles; other loops keep theirs.
                                if let Some(entry) = sides.get_mut(k) {
                                    entry.clear();
                                }
                            }
                        }
                    }
                    if sides.iter().all(Vec::is_empty) {
                        sides.clear();
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Copies: mirror, patterns, move, scale

/// Curves and lone points named in `entities`.
fn entities(sk: &Sketch, p: &Value, cmd: &str) -> Result<(Vec<usize>, Vec<usize>)> {
    let ids = string_list(cmd, p, "entities")?;
    if ids.is_empty() {
        return Err(bad(cmd, "`entities` must list sketch curves or points"));
    }
    let (mut cs, mut ps) = (Vec::new(), Vec::new());
    for id in &ids {
        if let Some(c) = sk.curve_index(id) {
            cs.push(c);
        } else if let Some(q) = sk.resolve_point(id) {
            ps.push(q);
        } else {
            return Err(bad(cmd, format!("unknown sketch entity `{id}`")));
        }
    }
    Ok((cs, ps))
}

/// `cs` with every curve of each closed group a curve of `cs` or a point of `ps` belongs to: its
/// members, its loose points (into `ps`), and its axis with `axes`. Returns those groups' ids.
/// The curves of a group open for editing its contents move on their own.
fn with_groups(sk: &Sketch, cs: &mut Vec<usize>, ps: &mut Vec<usize>, axes: bool) -> Vec<String> {
    let mut groups = sk.groups_touching(cs, ps);
    groups.retain(|id| sk.groups.iter().any(|b| b.id == *id && !b.is_open()));
    for c in sk.group_curves(&groups, axes) {
        if !cs.contains(&c) {
            cs.push(c);
        }
    }
    for b in sk.groups.iter().filter(|b| groups.contains(&b.id)) {
        for pid in &b.loose {
            if let Some(pi) = sk.point_index(pid)
                && !ps.contains(&pi)
            {
                ps.push(pi);
            }
        }
    }
    groups
}

/// The closed groups all of whose members are among the curves `cs` or the text links `links`,
/// with their axes taken out of `cs`: their copies get axes of their own.
fn whole_groups(sk: &Sketch, cs: &mut Vec<usize>, links: &[String]) -> Vec<String> {
    let whole: Vec<String> = sk
        .groups
        .iter()
        .filter(|b| {
            !b.is_open()
                && !b.curves.is_empty()
                && b.curves.iter().all(|c| {
                    sk.curve_index(c)
                        .is_some_and(|i| cs.contains(&i) || sk.curves.get(i).and_then(|cu| cu.link.as_ref()).is_some_and(|l| links.contains(l)))
                })
        })
        .map(|b| b.id.clone())
        .collect();
    let axes: Vec<usize> = sk.groups.iter().filter(|b| whole.contains(&b.id)).filter_map(|b| sk.curve_index(&b.axis)).collect();
    cs.retain(|c| !axes.contains(c));
    whole
}

/// After a copy of the curves `originals` as `copies` (the same order) and `copied_texts`
/// (each original text link id with its copied curve indices), each of the groups `groups` whose
/// members were all copied gets a new group of its copies, with its scale, name and transformed
/// axis pose.
fn copy_groups(
    sk: &mut Sketch,
    groups: &[String],
    originals: &[usize],
    copies: &[usize],
    copied_texts: &[(String, Vec<usize>)],
    place: &dyn Fn(Vec2) -> Vec2,
    ang: f64,
) -> Result<()> {
    for id in groups {
        let Some(b) = sk.groups.iter().find(|b| b.id == *id).cloned() else { continue };
        let mut ids: Vec<String> = Vec::new();
        let mut seen_texts: std::collections::HashSet<&str> = std::collections::HashSet::new();
        let mut complete = true;
        for c in &b.curves {
            let Some(i) = sk.curve_index(c) else {
                complete = false;
                break;
            };
            if let Some(link) = sk.curves.get(i).and_then(|cu| cu.link.as_deref()).filter(|_| sk.is_text_curve(i)) {
                if seen_texts.insert(link) {
                    if let Some((_, text_copies)) = copied_texts.iter().find(|(old, _)| old == link) {
                        for &n in text_copies {
                            if let Some(cu) = sk.curves.get(n) {
                                ids.push(cu.id.clone());
                            }
                        }
                    } else {
                        complete = false;
                        break;
                    }
                }
            } else if let Some(k) = originals.iter().position(|o| *o == i)
                && let Some(cu) = copies.get(k).and_then(|n| sk.curves.get(*n))
            {
                ids.push(cu.id.clone());
            } else {
                complete = false;
                break;
            }
        }
        if complete && !ids.is_empty() {
            match sk.group_axis_pose(&b.axis) {
                Some((origin, axis_angle)) => {
                    sk.make_group_at(&ids, b.scale, place(origin), axis_angle + ang, b.name.clone())?;
                }
                None => {
                    sk.make_group(&ids, b.scale, None, b.name.clone())?;
                }
            }
        }
    }
    Ok(())
}

/// `cs` with the ellipse of every axis line in it and the axis lines of every ellipse in it: an
/// ellipse, or one of its axes, moved, turned or scaled takes the rest along, as a drag does,
/// instead of leaving the axes behind its centre or pulling an axis off the ellipse.
fn with_ellipse_axes(sk: &Sketch, cs: &mut Vec<usize>) {
    let ellipses: Vec<usize> = cs.iter().filter_map(|&l| sk.ellipse_of_axis(l)).collect();
    for e in ellipses {
        if !cs.contains(&e) {
            cs.push(e);
        }
    }
    let axes: Vec<usize> = cs
        .iter()
        .filter_map(|&e| sk.ellipse_axis_lines(e))
        .flat_map(|(major, minor)| major.map(|(l, _)| l).into_iter().chain(minor.map(|(l, ..)| l)))
        .collect();
    for l in axes {
        if !cs.contains(&l) {
            cs.push(l);
        }
    }
}

/// Points used by curves plus lone points, in a stable order.
fn involved_points(sk: &Sketch, cs: &[usize], ps: &[usize]) -> Vec<usize> {
    let mut v: Vec<usize> = Vec::new();
    for c in cs {
        if let Some(k) = sk.curves.get(*c).map(|c| &c.kind) {
            v.extend(k.point_ids());
        }
    }
    v.extend(ps);
    let mut out = Vec::new();
    for q in v {
        if !out.contains(&q) {
            out.push(q);
        }
    }
    out
}

/// The free points that ride on the moved points alone (#15697): on no curve, neither fixed nor
/// linked, and held only by constraints whose other points all move, like a rounded rectangle's
/// centre kept at the middle of its construction diagonal. They move too: left behind, the solve
/// drags the moved shape back toward them and bends it.
fn riders(sk: &Sketch, moved: &[usize]) -> Vec<usize> {
    (0..sk.points.len())
        .filter(|q| !moved.contains(q))
        .filter(|&q| sk.points.get(q).is_some_and(|p| !p.fixed && p.link.is_none()))
        .filter(|&q| !sk.curves.iter().any(|c| c.kind.point_ids().contains(&q)))
        .filter(|&q| {
            let mut tied = sk.constraints.iter().map(|c| sk.constraint_points(&c.kind)).filter(|pts| pts.contains(&q)).peekable();
            tied.peek().is_some() && tied.all(|pts| pts.iter().all(|p| *p == q || moved.contains(p)))
        })
        .collect()
}

/// Copy curves and points through `f`. `flip` reverses arcs (mirroring). `keep(p)`: reuse the
/// original point instead of copying it (points on a mirror line). Returns the new curves and
/// the point map (original → copy).
fn copy_through(
    sk: &mut Sketch,
    cs: &[usize],
    ps: &[usize],
    f: &dyn Fn(Vec2) -> Vec2,
    flip: bool,
    keep: &dyn Fn(Vec2) -> bool,
    scale_r: f64,
) -> Result<(Vec<usize>, Vec<(usize, usize)>)> {
    copy_onto(sk, cs, ps, f, flip, &|q, pos| keep(pos).then_some(q), scale_r)
}

/// [`copy_through`], with the point that stands for a copy chosen by index: `stand_in(q, pos)`
/// is the existing point the copy of point `q` at `pos` uses, or `None` for a new one.
fn copy_onto(
    sk: &mut Sketch,
    cs: &[usize],
    ps: &[usize],
    f: &dyn Fn(Vec2) -> Vec2,
    flip: bool,
    stand_in: &dyn Fn(usize, Vec2) -> Option<usize>,
    scale_r: f64,
) -> Result<(Vec<usize>, Vec<(usize, usize)>)> {
    let mut sources = cs.to_vec();
    let spline_ids: std::collections::BTreeSet<String> = cs
        .iter()
        .filter_map(|index| sk.curves.get(*index))
        .filter(|curve| matches!(curve.kind, CurveKind::Spline { .. }))
        .map(|curve| curve.id.clone())
        .collect();
    sources.extend(
        sk.curves
            .iter()
            .enumerate()
            .filter_map(|(index, curve)| curve.spline_guide_owner().is_some_and(|parent| spline_ids.contains(parent)).then_some(index)),
    );
    let mut seen = std::collections::BTreeSet::new();
    sources.retain(|source| seen.insert(*source));
    if sk.curves.len().saturating_add(sources.len()) > solidcraft_sketch::limits::max_curves() {
        return Err(solidcraft_sketch::SketchError::TooLarge.into());
    }
    let pts = involved_points(sk, &sources, ps);
    // A batch indexes the sketch's ids once, so each new point and curve id costs one lookup
    // instead of a search of the whole sketch (#28132). It makes the same ids with the same
    // checks: its index holds what `Sketch::add_point` and `Sketch::fresh` would search, the
    // points added here included, and the curve ids it hands out are taken by the curves
    // pushed below, after it, as before.
    let mut batch = sk.batch();
    #[cfg(test)]
    tests::count_id_scan();
    let mut map: Vec<(usize, usize)> = Vec::new();
    // `map` stays the callers' list of pairs; `copy_of` finds a point's copy in one lookup. The
    // first pair for a point wins, as the search of `map` from its front found it (`pts` lists
    // each point once, so there is only one).
    let mut copy_of: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for q in &pts {
        let pos = batch.sketch().point(*q).unwrap_or_default();
        let n = match stand_in(*q, pos) {
            Some(point) => point,
            None => batch.add_point(f(pos), None)?,
        };
        map.push((*q, n));
        copy_of.entry(*q).or_insert(n);
    }
    let m = |q: usize| {
        #[cfg(test)]
        tests::count_map_probes(1);
        copy_of.get(&q).copied().unwrap_or(q)
    };
    let mut made = Vec::new();
    let mut clones = Vec::with_capacity(sources.len());
    let mut curve_map = std::collections::BTreeMap::new();
    for c in &sources {
        let Some(cu) = batch.sketch().curves.get(*c).cloned() else { continue };
        let mut kind = cu.kind.clone();
        kind.map_points(&m);
        let helper_line = cu.spline_guide_owner().is_some();
        let (kind, prefix) = match cu.kind {
            CurveKind::Ellipse { r, .. } => {
                if let CurveKind::Ellipse { r: slot, .. } = &mut kind {
                    *slot = r * scale_r;
                }
                (kind, "e")
            }
            CurveKind::Spline { .. } => (kind, "s"),
            CurveKind::Conic { .. } => (kind, "n"),
            CurveKind::Line { a, b } => (CurveKind::Line { a: m(a), b: m(b) }, if helper_line { "h" } else { "l" }),
            CurveKind::Circle { c, r } => (CurveKind::Circle { c: m(c), r: r * scale_r }, "c"),
            CurveKind::Arc { c, a, b } => {
                if flip {
                    (CurveKind::Arc { c: m(c), a: m(b), b: m(a) }, "a")
                } else {
                    (CurveKind::Arc { c: m(c), a: m(a), b: m(b) }, "a")
                }
            }
        };
        let id = batch.fresh(prefix)?;
        // A mirrored or patterned infinite line is an infinite line too (#1359).
        let infinite = cu.infinite && matches!(kind, CurveKind::Line { .. });
        let clone = Curve {
            id,
            kind,
            construction: cu.construction,
            reversed: if flip { !cu.reversed } else { cu.reversed },
            link: None,
            centerline: false,
            fixed: false,
            infinite,
            spline_handle_of: cu.spline_handle_of,
            spline_control_polygon_of: cu.spline_control_polygon_of,
            cut_from: None,
        };
        curve_map.insert(cu.id, clone.id.clone());
        clones.push(clone);
    }
    drop(batch);
    for clone in &mut clones {
        for owner in [&mut clone.spline_handle_of, &mut clone.spline_control_polygon_of] {
            *owner = owner.as_ref().and_then(|parent| curve_map.get(parent).cloned());
        }
        sk.curves.push(clone.clone());
        made.push(sk.curves.len() - 1);
    }
    Ok((made, map))
}

/// The curve that already is the mirror image of curve `c` through `f` (`c` itself, such as a circle
/// on the mirror line, before another one), with the points of `c` beside the points that lie on
/// their images. `None` when it is still to be drawn. A spline with its own knots counts as new.
fn drawn_image(sk: &Sketch, c: usize, f: &dyn Fn(Vec2) -> Vec2) -> Option<(usize, Vec<(usize, usize)>)> {
    const NEAR: f64 = TOL * 10.0;
    let at = |q: &usize| sk.point(*q).unwrap_or_default();
    let images = |points: &[usize]| points.iter().map(|q| f(at(q))).collect::<Vec<Vec2>>();
    let places = |points: &[usize]| points.iter().map(at).collect::<Vec<Vec2>>();
    let alike = |r: f64, s: f64| (r - s).abs() < NEAR;
    let on = |p: &usize, q: &usize| same_place(f(at(p)), at(q), NEAR);
    // Which points of a curve run through `from` lie on which of one run through `to`.
    let run = |from: &[usize], to: &[usize], closed: bool, keep: &dyn Fn(ImageOrder) -> bool| {
        let order = image_orders(&images(from), &places(to), closed, NEAR).find(|order| keep(*order))?;
        from.iter().enumerate().map(|(i, p)| Some((*p, *to.get(order.point(i, to.len()))?))).collect::<Option<Vec<_>>>()
    };
    let source = sk.curves.get(c).filter(|curve| curve.spline_guide_owner().is_none())?;
    std::iter::once(c).chain((0..sk.curves.len()).filter(|other| *other != c)).find_map(|index| {
        let other = sk.curves.get(index)?;
        let pairs = match (&source.kind, &other.kind) {
            (CurveKind::Line { a, b }, CurveKind::Line { a: p, b: q }) if source.infinite == other.infinite => {
                run(&[*a, *b], &[*p, *q], false, &|_| true)?
            }
            (CurveKind::Circle { c, r }, CurveKind::Circle { c: d, r: s }) if on(c, d) && alike(*r, *s) => vec![(*c, *d)],
            // A mirrored arc runs the other way round.
            (CurveKind::Arc { c, a, b }, CurveKind::Arc { c: d, a: p, b: q }) if on(c, d) => {
                let mut pairs = run(&[*a, *b], &[*p, *q], false, &|order| order.reversed)?;
                pairs.push((*c, *d));
                pairs
            }
            (CurveKind::Ellipse { c, m, r }, CurveKind::Ellipse { c: d, m: n, r: s }) if on(c, d) && alike(*r, *s) => {
                if on(m, n) {
                    vec![(*c, *d), (*m, *n)]
                } else if same_place(opposite(f(at(m)), at(d)), at(n), NEAR) {
                    // The other end of the major axis draws the same ellipse.
                    vec![(*c, *d)]
                } else {
                    return None;
                }
            }
            (CurveKind::Conic { a, b, apex, rho }, CurveKind::Conic { a: p, b: q, apex: top, rho: s }) if on(apex, top) && (rho - s).abs() < TOL => {
                let mut pairs = run(&[*a, *b], &[*p, *q], false, &|_| true)?;
                pairs.push((*apex, *top));
                pairs
            }
            (
                CurveKind::Spline { pts, control, degree, periodic, nurbs: None, handles },
                CurveKind::Spline { pts: to, control: k, degree: d, periodic: loops, nurbs: None, handles: held },
            ) if (control, degree, periodic, handles.len()) == (k, d, loops, held.len()) => {
                // A handle stands ahead of its point, so where the curves run opposite ways the
                // image of the one stands across the point from the other.
                run(pts, to, *periodic, &|order| {
                    handles.iter().enumerate().all(|(i, handle)| {
                        let i = order.point(i, to.len());
                        let (Some(point), Some(other)) = (to.get(i), held.get(i)) else { return false };
                        let ahead = if order.reversed { opposite(at(other), at(point)) } else { at(other) };
                        same_place(f(at(handle)), ahead, NEAR)
                    })
                })?
            }
            _ => return None,
        };
        Some((index, pairs))
    })
}

/// Add `kind` when it takes a freedom away: one the sketch's other constraints already hold, such as
/// the symmetry of a rectangle's second pair of corners, would only stand there as redundant.
fn add_if_free(sk: &mut Sketch, kind: ConstraintKind, cons: &mut Vec<String>) -> Result<()> {
    let mut tied = sk.clone();
    let id = add_c(&mut tied, kind)?;
    if dof_now(&tied) < dof_now(sk) {
        *sk = tied;
        cons.push(id);
    }
    Ok(())
}

fn mirror(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.mirror";
    let join = bool_(p, "join").unwrap_or(false);
    let origin_axis =
        p.get("line").filter(|line| line.is_object()).map(|line| super::sketch_project::origin_axis_line(s, p, line, cmd)).transpose()?;
    let (out, info) = edit(s, p, cmd, false, |sk, _| {
        let (cs, ps) = entities(sk, p, cmd)?;
        let l = if let Some((source, geom)) = origin_axis {
            let link =
                sk.links.iter().find(|link| link.kind == solidcraft_sketch::LinkKind::Project && link.source == source).map(|link| link.id.clone());
            let link = match link {
                Some(link) => link,
                None => {
                    let link = sk.add_link(solidcraft_sketch::LinkKind::Project, source, &geom)?;
                    // A mirror line is reference geometry: it stays out of profiles, as the
                    // sketch's own axes do.
                    for c in sk.link_curves(&link) {
                        if let Some(curve) = sk.curves.get_mut(c) {
                            curve.construction = true;
                        }
                    }
                    link
                }
            };
            sk.link_curves(&link).first().copied().ok_or_else(|| bad(cmd, "the axis does not resolve to a straight line"))?
        } else {
            line_or_axis_ref(sk, p.get("line"), cmd, "line")?
        };
        let Some(Shape::Line { a, b }) = sk.shape(l) else {
            return Err(bad(cmd, "the mirror must be a straight curve of this sketch or an origin axis in its plane"));
        };
        let u = (b - a).normalized().ok_or_else(|| bad(cmd, "degenerate mirror line"))?;
        let refl = move |q: Vec2| across(q, a, u);
        let on_line = move |q: Vec2| u.cross(q - a).abs() < TOL * 10.0;
        // Each curve once: the copies come one per curve, in this order, and each is tied to its
        // source by position below (#24228).
        let mut listed = std::collections::BTreeSet::new();
        let mut cs: Vec<usize> = cs.into_iter().filter(|c| *c != l && listed.insert(*c)).collect();
        // With `join`, a point an earlier mirror across this line tied to its copy keeps that
        // copy, so curves mirrored one after another meet there as their sources do (#15341).
        let mut copies = std::collections::BTreeMap::new();
        let mut cons = Vec::new();
        if join {
            for constraint in &sk.constraints {
                if let ConstraintKind::Symmetric { p, q, l: line } = constraint.kind
                    && line == l
                {
                    copies.entry(p).or_insert(q);
                    copies.entry(q).or_insert(p);
                }
            }
            // A curve whose image is drawn already is not copied; the two are tied instead. So are
            // the ones the curves to copy start from, a line across the mirror line for one, so
            // that the copies start from their points.
            let touched = involved_points(sk, &cs, &ps);
            let meets = |c: &usize| *c != l && sk.curves.get(*c).is_some_and(|curve| touched.iter().any(|q| curve.kind.uses(*q)));
            let drawn: Vec<_> = (0..sk.curves.len()).filter(meets).filter_map(|c| Some((c, drawn_image(sk, c, &refl)?))).collect();
            cs.retain(|c| !drawn.iter().any(|(source, _)| source == c));
            for (source, (image, pairs)) in drawn {
                for (p, q) in pairs {
                    if p == q {
                        let on_it = ConstraintKind::PointOnCurve { p, c: l };
                        if !sk.curves.get(l).is_some_and(|line| line.kind.uses(p)) && !sk.constraints.iter().any(|x| x.kind == on_it) {
                            add_if_free(sk, on_it, &mut cons)?;
                        }
                    } else if !copies.contains_key(&p) && !copies.contains_key(&q) {
                        copies.insert(p, q);
                        copies.insert(q, p);
                        add_if_free(sk, ConstraintKind::Symmetric { p, q, l }, &mut cons)?;
                    }
                }
                if image != source && matches!(sk.curves.get(source).map(|c| &c.kind), Some(CurveKind::Circle { .. } | CurveKind::Ellipse { .. })) {
                    add_if_free(sk, ConstraintKind::Equal { a: source, b: image }, &mut cons)?;
                }
            }
        }
        // A point tied to its copy keeps it on the line too: both have come to lie there.
        let stand_in = |q: usize, pos: Vec2| copies.get(&q).copied().or_else(|| on_line(pos).then_some(q));
        let (made, map) = copy_onto(sk, &cs, &ps, &refl, true, &stand_in, 1.0)?;
        for (o, n) in &map {
            if copies.get(o) == Some(n) {
                // They are tied already.
            } else if o != n {
                cons.push(add_c(sk, ConstraintKind::Symmetric { p: *o, q: *n, l })?);
            } else if join && sk.constraints.iter().any(|x| matches!(x.kind, ConstraintKind::PointOnCurve { p, c } if p == *o && c == l)) {
                // Drawn onto the line, or mirrored with an earlier curve: it is held there.
            } else if !sk.curves.get(l).is_some_and(|curve| curve.kind.point_ids().contains(o)) {
                // A shared endpoint must stay on the mirror line as the source changes.
                cons.push(add_c(sk, ConstraintKind::PointOnCurve { p: *o, c: l })?);
            }
        }
        // A circle's radius and an ellipse's minor radius are not points: Equal ties them (#24228).
        for (o, n) in cs.iter().zip(&made) {
            if matches!(sk.curves.get(*o).map(|c| &c.kind), Some(CurveKind::Circle { .. } | CurveKind::Ellipse { .. })) {
                cons.push(add_c(sk, ConstraintKind::Equal { a: *o, b: *n })?);
            }
        }
        let mut selected = std::collections::BTreeSet::new();
        let selected_count = cs.iter().filter(|source| selected.insert(**source)).count();
        let reported = made.get(..selected_count).ok_or_else(|| bad(cmd, "copied curves changed while mirroring"))?;
        Ok((ids_of(sk, reported), cons))
    })?;
    reply(cmd, MirrorResult { curves: out.0, constraints: out.1, sketch: info, created: None, param_warnings: Vec::new() })
}

fn point_or_ref(sk: &Sketch, p: &Value, k: &str, cmd: &str) -> Result<Vec2> {
    match p.get(k) {
        Some(Value::String(r)) => sk.resolve_point(r).and_then(|i| sk.point(i)).ok_or_else(|| bad(cmd, format!("unknown point `{r}`"))),
        Some(v) => vec2(v).ok_or_else(|| bad(cmd, format!("`{k}` must be [x, y] or a point id"))),
        None => Err(bad(cmd, format!("missing `{k}`"))),
    }
}

fn rotate(c: Vec2, ang: f64) -> impl Fn(Vec2) -> Vec2 {
    move |q: Vec2| {
        let d = q - c;
        let (s, co) = ang.det_sin_cos();
        c + Vec2::new(d.x * co - d.y * s, d.x * s + d.y * co)
    }
}

fn pattern_circular(s: &mut Session, p: &Value) -> Result<Value> {
    pattern::run(s, p, true)
}

fn pattern_rect(s: &mut Session, p: &Value) -> Result<Value> {
    pattern::run(s, p, false)
}

/// A curve or point of a pattern copy the caller picked, as it stands before a move.
struct PickedCopy {
    /// The id the caller picked.
    picked: String,
    /// The pattern's originals.
    originals: String,
    /// One of the relations that place the copy.
    relation: String,
    points: Vec<(usize, Vec2)>,
    /// A circle's or ellipse's own radius.
    radius: Option<(usize, f64)>,
    /// Whether the caller also picked a point this one copies.
    with_original: bool,
}

/// The radius a circle or ellipse holds outside its points.
fn own_radius(sk: &Sketch, c: usize) -> Option<f64> {
    match sk.curves.get(c)?.kind {
        CurveKind::Circle { r, .. } | CurveKind::Ellipse { r, .. } => Some(r),
        _ => None,
    }
}

/// The curves and points of pattern copies among the picked ones, each judged by itself: the copy
/// of one original can move while the copy of another stays.
fn picked_copies(sk: &Sketch, (cs, ps): (&[usize], &[usize])) -> Vec<PickedCopy> {
    if sk.patterns.is_empty() {
        return Vec::new();
    }
    let picked: std::collections::HashSet<&str> = cs
        .iter()
        .filter_map(|c| sk.curves.get(*c).map(|x| x.id.as_str()))
        .chain(ps.iter().filter_map(|q| sk.points.get(*q).map(|x| x.id.as_str())))
        .collect();
    let named: std::collections::HashSet<usize> = involved_points(sk, cs, ps).into_iter().collect();
    let curves: std::collections::HashMap<&str, usize> = sk.curves.iter().enumerate().map(|(i, c)| (c.id.as_str(), i)).collect();
    let points: std::collections::HashMap<&str, usize> = sk.points.iter().enumerate().map(|(i, p)| (p.id.as_str(), i)).collect();
    let mut out = Vec::new();
    for pattern in &sk.patterns {
        for copy in &pattern.instances {
            // Each point of the copy, with whether the point it copies was picked too.
            let copied: std::collections::HashMap<usize, bool> = copy
                .points
                .iter()
                .filter_map(|(p, q)| Some((*points.get(q.as_str())?, points.get(p.as_str()).is_some_and(|p| named.contains(p)))))
                .collect();
            let mut add = |id: &str, qs: Vec<usize>, radius: Option<(usize, f64)>| {
                out.push(PickedCopy {
                    picked: id.to_owned(),
                    originals: pattern.entities.join("`, `"),
                    relation: copy.constraints.first().cloned().unwrap_or_default(),
                    with_original: qs.iter().any(|q| copied.get(q) == Some(&true)),
                    points: qs.into_iter().filter_map(|q| Some((q, sk.point(q)?))).collect(),
                    radius,
                });
            };
            for id in copy.curves.iter().filter(|id| picked.contains(id.as_str())) {
                let Some(&c) = curves.get(id.as_str()) else { continue };
                let Some(curve) = sk.curves.get(c) else { continue };
                add(id, curve.kind.point_ids(), own_radius(sk, c).map(|r| (c, r)));
            }
            for (_, id) in copy.points.iter().filter(|(_, id)| picked.contains(id.as_str())) {
                if let Some(&q) = points.get(id.as_str()) {
                    add(id, vec![q], None);
                }
            }
        }
    }
    out
}

/// What a move says of the pattern copies it left where their pattern puts them.
struct StayedCopies {
    /// The ids the caller picked that stayed.
    ids: Vec<String>,
    warning: String,
}

/// A list of ids for a message, each once, in order.
fn quoted_ids<'a>(ids: impl Iterator<Item = &'a str>) -> String {
    let mut seen = std::collections::BTreeSet::new();
    ids.filter(|id| seen.insert(*id)).collect::<Vec<_>>().join("`, `")
}

/// Why Move, Transform or Scale cannot take a point the sketch holds: a fixed point stays where
/// it is; a projected one follows its source, so the refusal names the way out, changing the
/// source or Break Link (#35219).
fn held_point_refusal(x: &solidcraft_sketch::SPoint, cmd: &str) -> crate::EngineError {
    let id = &x.id;
    if x.link.is_some() {
        bad(cmd, format!("point `{id}` is projected and follows its source: change the source, or use Break Link on it first"))
    } else {
        bad(cmd, format!("point `{id}` is fixed and cannot move"))
    }
}

/// Move the points of the entities (in place) through `f`; circle radii scale by `k`. `picked`
/// is what the caller named: a pattern copy among them that the pattern puts straight back, its
/// originals left where they are, is not reported as moved. When nothing else picked moves (and
/// `moved_elsewhere` says no text or 3D curve did) the call is refused; otherwise the rest
/// moves and the answer names the copies that stayed.
#[allow(clippy::too_many_arguments)]
fn transform_in_place(
    sk: &mut Sketch,
    cs: &[usize],
    ps: &[usize],
    picked: (&[usize], &[usize]),
    f: &dyn Fn(Vec2) -> Vec2,
    k: f64,
    moved_elsewhere: bool,
    cmd: &str,
) -> Result<Option<StayedCopies>> {
    let copies = picked_copies(sk, picked);
    // Where the picked geometry stands now, to tell afterwards whether any of it moved.
    let picked_points: Vec<(usize, Vec2)> = if copies.is_empty() {
        Vec::new()
    } else {
        involved_points(sk, picked.0, picked.1).into_iter().filter_map(|q| Some((q, sk.point(q)?))).collect()
    };
    let picked_radii: Vec<(usize, f64)> =
        if copies.is_empty() { Vec::new() } else { picked.0.iter().filter_map(|&c| Some((c, own_radius(sk, c)?))).collect() };
    let mut pts = involved_points(sk, cs, ps);
    // A rounded pattern original's sharp corner is on none of its curves, but its copies follow
    // it: left behind, it would bend them (#34813).
    for corner in sk.pattern_corners_of(cs) {
        if !pts.contains(&corner) {
            pts.push(corner);
        }
    }
    // A point the sketch holds fixed, or one it projects from a body or another sketch, follows
    // its source: it cannot move by itself. The refusal names the point and says which of the
    // two it is, so the user knows what to move instead (#16164). One the transform takes onto
    // itself, as a turn or scale about the origin takes the origin, is left where it is (#24823).
    let held = |q: usize, x: &solidcraft_sketch::SPoint| match x.link.as_deref() {
        Some(_) => !sk.is_closed_group_text_point(q),
        None => x.fixed,
    };
    if let Some(x) = pts.iter().find_map(|q| sk.points.get(*q).filter(|&x| held(*q, x) && (f(x.pos) - x.pos).len() > TOL)) {
        return Err(held_point_refusal(x, cmd));
    }
    pts.retain(|q| sk.points.get(*q).is_some_and(|x| !held(*q, x)));
    // A point the origin holds goes where the move takes it: the coincidence that held it
    // there is dropped (#5034).
    let moved: Vec<usize> = pts
        .iter()
        .copied()
        .filter(|q| {
            let p = sk.point(*q).unwrap_or_default();
            (f(p) - p).len() > TOL
        })
        .collect();
    release_origin_holds(sk, &moved);
    for q in pts {
        if let Some(x) = sk.points.get_mut(q) {
            x.pos = f(x.pos);
        }
    }
    for c in cs {
        if let Some(Curve { kind: CurveKind::Circle { r, .. } | CurveKind::Ellipse { r, .. }, .. }) = sk.curves.get_mut(*c) {
            *r *= k;
        }
    }
    sk.follow_pattern_seeds();
    let stayed: Vec<&PickedCopy> = copies
        .iter()
        .filter(|copy| {
            let asked = copy.points.iter().any(|&(_, at)| (f(at) - at).len() > TOL) || copy.radius.is_some_and(|(_, r)| (r * k - r).abs() > TOL);
            let changed = copy.points.iter().any(|&(q, at)| sk.point(q).is_some_and(|now| now.dist(at) > TOL))
                || copy.radius.is_some_and(|(c, r)| own_radius(sk, c).is_some_and(|now| (now - r).abs() > TOL));
            // Picked with its original, a point the move leaves alone (a pivot) is not held back.
            asked && !changed && !copy.with_original
        })
        .collect();
    let Some(first) = stayed.first() else { return Ok(None) };
    let rest_moved = moved_elsewhere
        || picked_points.iter().any(|&(q, at)| sk.point(q).is_some_and(|now| now.dist(at) > TOL))
        || picked_radii.iter().any(|&(c, r)| own_radius(sk, c).is_some_and(|now| (now - r).abs() > TOL));
    if !rest_moved {
        return Err(bad(
            cmd,
            format!(
                "`{}` is a pattern copy and stays where its pattern puts it: pick the original (`{}`) instead, or delete the pattern relation `{}` \
                 to make the copies ordinary geometry",
                first.picked, first.originals, first.relation
            ),
        ));
    }
    // One relation frees the copies of one pattern: name one for each pattern that held some back.
    let relations = {
        let mut seen = std::collections::BTreeSet::new();
        stayed.iter().filter(|c| seen.insert(c.originals.as_str())).map(|c| c.relation.as_str()).collect::<Vec<_>>()
    };
    let originals = quoted_ids(stayed.iter().map(|c| c.originals.as_str()));
    let relations = quoted_ids(relations.into_iter());
    let picked_ids = quoted_ids(stayed.iter().map(|c| c.picked.as_str()));
    let mut ids: Vec<String> = stayed.iter().map(|c| c.picked.clone()).collect();
    ids.sort_unstable();
    ids.dedup();
    let (what, relation) = if ids.len() == 1 {
        ("is a pattern copy and stayed where its pattern puts it", "relation")
    } else {
        (
            "are pattern copies and stayed where their pattern puts them",
            if stayed.iter().any(|c| c.relation != first.relation) { "relations" } else { "relation" },
        )
    };
    let warning = format!(
        "`{picked_ids}` {what}; the rest moved. To move the copies too, pick the original (`{originals}`), or delete the pattern {relation} \
         `{relations}` to make the copies ordinary geometry"
    );
    Ok(Some(StayedCopies { ids, warning }))
}

/// Turn the constraints tied to the sketch axes with geometry rotated by `angle` (radians), when
/// every point they refer to is in `moved`: horizontal and vertical relations and dimensions swap
/// at odd quarter turns and stay at half turns, and a line's angle dimension turns with the line,
/// its parameter too. Horizontal and vertical relations and dimensions cannot hold at any other
/// angle and are removed; when the removed ones held both horizontal and vertical lines, parallel
/// and perpendicular relations between those lines take their place so a rectangle stays one at
/// the new angle (returned as `{id, kind}`). Every other constraint keeps its meaning under a
/// rigid move.
fn rotate_axis_constraints(sk: &mut Sketch, doc: &mut solidcraft_doc::Document, moved: &[usize], angle: f64) -> Result<Vec<Value>> {
    let quarters = angle.rem_euclid(TAU) / FRAC_PI_2;
    let turns = quarters.round();
    if turns.rem_euclid(4.0) == 0.0 && (quarters - turns).abs() < 1e-10 {
        return Ok(Vec::new());
    }
    let square = (quarters - turns).abs() < 1e-10;
    let odd = square && turns.rem_euclid(2.0) == 1.0;
    let curves = &sk.curves;
    let mut angles = Vec::new();
    let (mut level, mut upright) = (Vec::new(), Vec::new());
    sk.constraints.retain_mut(|c| {
        if c.driven {
            return true;
        }
        let (mut points, refs) = c.kind.indices();
        for l in refs {
            match curves.get(l) {
                Some(curve) => points.extend(curve.kind.point_ids()),
                None => return true,
            }
        }
        if points.is_empty() || !points.iter().all(|q| moved.contains(q)) {
            return true;
        }
        use ConstraintKind::*;
        let swapped = match c.kind {
            Horizontal { l } => Vertical { l },
            Vertical { l } => Horizontal { l },
            HorizontalPoints { p, q } => VerticalPoints { p, q },
            VerticalPoints { p, q } => HorizontalPoints { p, q },
            DistanceX { p, q, value } => DistanceY { p, q, value },
            DistanceY { p, q, value } => DistanceX { p, q, value },
            PointCircleDistance { p, c, value, inside, far, axis } if !axis.is_aligned() => {
                PointCircleDistance { p, c, value, inside, far, axis: axis.quarter_turned() }
            }
            CircleCircleDistance { a, b, value, circles, axis } if !axis.is_aligned() => {
                CircleCircleDistance { a, b, value, circles, axis: axis.quarter_turned() }
            }
            LineAngle { l, value } => {
                let turned = (value + angle + PI).rem_euclid(TAU) - PI;
                c.kind = LineAngle { l, value: turned };
                if let Some(name) = &c.param {
                    angles.push((name.clone(), turned));
                }
                return true;
            }
            _ => return true,
        };
        if odd {
            c.kind = swapped;
        }
        if !square {
            match c.kind {
                Horizontal { l } => level.push(l),
                Vertical { l } => upright.push(l),
                _ => {}
            }
        }
        square
    });
    let added = keep_rectangles(sk, &level, &upright);
    for (name, turned) in angles {
        let Some(param) = doc.param(&name) else { continue };
        let degrees = (angle.to_degrees() * 1e6).round() / 1e6;
        // A literal becomes the new angle; a formula keeps its references and gains the turn.
        let expr = if solidcraft_doc::expr::references(&param.expr).is_empty() {
            format!("{} deg", (turned.to_degrees() * 1e6).round() / 1e6)
        } else {
            format!("({}) + {degrees} deg", solidcraft_doc::expr::without_formula_marker(&param.expr))
        };
        doc.set_param(&name, &expr, None, None)?;
    }
    Ok(added)
}

/// The directions a turn gives a pattern: for each of its two, the turned one, or `None` where its
/// line turns along and keeps setting it.
struct TurnedPattern {
    id: String,
    dirs: [Option<Vec2>; 2],
}

/// The directions of each rectangular pattern whose originals and copies are all in the selection,
/// turned by `angle` (radians), so its copies turn with it instead of going back to where the old
/// direction puts them. A direction line that turns along keeps setting its direction; one left
/// behind sets it no longer, as for a pattern in a turned group. Read before anything moves: a line
/// left behind can have an end on what turns. A closed group turns the patterns it carries itself,
/// and a circular pattern's copies follow its centre.
fn turned_patterns(sk: &Sketch, curves: &[usize], points: &[usize], angle: f64) -> Vec<TurnedPattern> {
    if angle.rem_euclid(TAU) == 0.0 {
        return Vec::new();
    }
    let points = involved_points(sk, curves, points);
    let turn = rotate(Vec2::ZERO, angle);
    let turned = |dir: Option<Vec2>, line: Option<&str>| {
        let along = line
            .and_then(|line| sk.curve_index(line))
            .and_then(|l| sk.curves.get(l))
            .is_some_and(|l| l.kind.point_ids().iter().all(|q| points.contains(q)));
        if along { None } else { pattern::line_direction(sk, line).or(dir).map(&turn) }
    };
    sk.patterns
        .iter()
        .filter(|p| !sk.is_closed_group_pattern(&p.id) && !sk.pattern_has_open_seed_group(p) && whole_pattern_in(sk, p, curves, &points))
        .filter_map(|pattern| {
            let SketchPatternKind::Rectangular { dir, dir2, direction, direction2, .. } = &pattern.kind else { return None };
            Some(TurnedPattern { id: pattern.id.clone(), dirs: [turned(Some(*dir), direction.as_deref()), turned(*dir2, direction2.as_deref())] })
        })
        .collect()
}

/// Give the patterns the directions [`turned_patterns`] read for them, once the selection has turned.
fn turn_patterns(sk: &mut Sketch, turned: Vec<TurnedPattern>) -> Result<()> {
    for TurnedPattern { id, dirs: [first, second] } in turned {
        let Some(index) = sk.patterns.iter().position(|p| p.id == id) else { continue };
        let Some(mut kind) = sk.patterns.get(index).map(|p| p.kind.clone()) else { continue };
        if let SketchPatternKind::Rectangular { dir, dir2, direction, direction2, .. } = &mut kind {
            if let Some(turned) = first {
                (*dir, *direction) = (turned, None);
            }
            if let Some(turned) = second {
                (*dir2, *direction2) = (Some(turned), None);
            }
        }
        sk.update_pattern(index, kind)?;
    }
    Ok(())
}

/// Lines that were held horizontal and vertical lose both when turned off the axes. Where there
/// were some of each, hold them parallel among themselves and one pair perpendicular, so the
/// shape stays square to itself. A relation the rest of the sketch already implies, or that would
/// conflict, is not added.
fn keep_rectangles(sk: &mut Sketch, level: &[usize], upright: &[usize]) -> Vec<Value> {
    let (Some(&h), Some(&v)) = (level.first(), upright.first()) else { return Vec::new() };
    use ConstraintKind::*;
    let wanted = level
        .iter()
        .skip(1)
        .map(|&b| Parallel { a: h, b })
        .chain(upright.iter().skip(1).map(|&b| Parallel { a: v, b }))
        .chain([Perpendicular { a: h, b: v }]);
    let mut added = Vec::new();
    for kind in wanted {
        if sk.same_constraint(&kind).is_some() {
            continue;
        }
        let name = kind.name();
        let Ok(id) = sk.add_constraint(kind, None) else { continue };
        let mut probe = sk.clone();
        let report = solidcraft_sketch::solve(&mut probe);
        if report.status != solidcraft_sketch::SolveStatus::Solved || report.redundant.contains(&id) {
            sk.constraints.retain(|c| c.id != id);
        } else {
            added.push(json!({"id": id, "kind": name}));
        }
    }
    added
}

/// Drop the coincidences that held the moved points to the sketch's origin: a move translates
/// the geometry it is given, and the origin does not travel with it (#5034).
fn release_origin_holds(sk: &mut Sketch, pts: &[usize]) {
    let Some(origin) = sk.point_index("origin") else { return };
    sk.constraints.retain(
        |c| !matches!(&c.kind, ConstraintKind::Coincident { p, q } if (pts.contains(p) && *q == origin) || (pts.contains(q) && *p == origin)),
    );
}

/// Separate drawn wires from planar entities. Their fit points use either the owner's local
/// frame or the legacy world frame, so each must turn about the sketch plane in that frame.
fn drawn_copy_selection(s: &Session, p: &Value, ids: Vec<String>) -> Result<(Vec<String>, Vec<(Wire, Plane)>)> {
    let cmd = "sketch.move";
    let id = sketch_store::target(s, p, cmd)?;
    let sk = sketch_store::read(&s.doc, id)?;
    let mut planar = Vec::new();
    let mut drawn: Vec<(Wire, Plane)> = Vec::new();
    for entity in ids {
        let Some(wire) = sk.wires.iter().find(|w| w.id == entity) else {
            planar.push(entity);
            continue;
        };
        if wire.link.is_some() || (wire.fit.is_empty() && wire.exact.is_empty()) {
            return Err(bad(cmd, "Copy supports drawn 3D curves; reference wires cannot be copied"));
        }
        if drawn.iter().any(|(w, _)| w.id == entity) {
            continue;
        }
        let plane = match wire.space {
            WireSpace::Component => s.model.state().sketch(id).map(|sk| sk.plane),
            WireSpace::World => s.world_state()?.sketch(id).map(|sk| sk.plane),
        }
        .ok_or_else(|| bad(cmd, "sketch plane is unavailable"))?;
        drawn.push((wire.clone(), plane));
    }
    Ok((planar, drawn))
}

fn move_copy(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.move";
    if let Some(spatial) = SpatialMoveParams::read(p).map_err(|e| bad(cmd, e))? {
        return spatial_move::run(s, p, spatial);
    }
    move_copy_in_plane(s, p)
}

fn move_copy_in_plane(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.move";
    let t = if p.get("translate").is_some() { req_move2(cmd, p, "translate")? } else { Vec2::ZERO };
    let ang = if p.get("angle").is_some() { num(p, "angle").ok_or_else(|| bad(cmd, "`angle` must be finite"))? } else { 0.0 }.to_radians();
    let copy = bool_(p, "copy").unwrap_or(false);
    let z = match p.get("z") {
        None => 0.0,
        Some(v) => v.as_f64().filter(|z| z.is_finite() && z.abs() <= 1e6).ok_or_else(|| bad(cmd, "`z` must be a distance in mm"))?,
    };
    let rotate_constraints = optional_flag(p, "rotate_constraints", true, cmd)?;
    let state = if s.sheet_sketching() {
        None
    } else {
        let sketch = sketch_store::target(s, p, cmd)?;
        s.model.state().sketch(sketch).map(|ss| ss.sketch.clone())
    };
    let wires: Vec<String> = state.as_ref().map(|sk| sk.wires.iter().map(|w| w.id.clone()).collect()).unwrap_or_default();
    let (mut moved_drawn, mut plane_picks) = (Vec::new(), Vec::new());
    for e in string_list(cmd, p, "entities")? {
        // `<wire>.start`, `.end`, `.through` and `.<n>` pick a drawn point as `<wire>@<n>` does (#31004).
        if let Some(wp) = state.as_ref().filter(|_| !wires.contains(&e)).and_then(|sk| sk.wire_point(&e)) {
            moved_drawn.push((wp.wire, Some(wp.index)));
            continue;
        }
        match e.split_once('@') {
            Some((w, i)) if wires.iter().any(|x| x == w) => {
                moved_drawn.push((w.to_string(), Some(i.parse::<usize>().map_err(|_| bad(cmd, format!("`{e}`: no such drawn point")))?)))
            }
            None if wires.contains(&e) => moved_drawn.push((e, None)),
            _ => plane_picks.push(e),
        }
    }
    if copy && moved_drawn.iter().any(|(_, index)| index.is_some()) {
        return Err(bad(cmd, "not supported yet: copying drawn 3D points"));
    }
    let mut p = p.clone();
    if let (false, Some(o)) = (copy, p.as_object_mut()) {
        o.insert("entities".into(), json!(plane_picks));
    }
    let p = &p;
    let mut moved_ids: Vec<String> = Vec::new();
    for (w, _) in moved_drawn.iter().filter(|_| !copy) {
        if !moved_ids.contains(w) {
            moved_ids.push(w.clone());
        }
    }
    if !copy && !moved_drawn.is_empty() {
        let c = match (p.get("center"), &state) {
            (Some(_), Some(sk)) => point_or_ref(sk, p, "center", cmd)?,
            _ => Vec2::ZERO,
        };
        let rot = rotate(c, ang);
        let (_, info) = super::sketch_3d::move_drawn(s, p, cmd, &moved_drawn, z, &|q: Vec2| rot(q) + t)?;
        if plane_picks.is_empty() {
            let curves = moved_ids;
            return reply(
                cmd,
                MoveResult {
                    curves,
                    released: Vec::new(),
                    added: Vec::new(),
                    promoted: None,
                    removed_constraints: None,
                    sketch: info,
                    created: None,
                    warning: None,
                    param_warnings: Vec::new(),
                },
            );
        }
    }
    let selection = string_list(cmd, p, "entities")?;
    let (planar, drawn) = if copy { drawn_copy_selection(s, p, selection)? } else { (selection, Vec::new()) };
    // Only drawn 3D curves name the sketch they join in; a drawing's sheet sketch has none.
    let target = if drawn.is_empty() { None } else { Some(sketch_store::target(s, p, cmd)?) };
    let mut released = Vec::new();
    let mut added = Vec::new();
    let mut warning = None;
    let (out, info) = edit(s, p, cmd, false, |sk, doc| {
        let (mut cs, mut ps) =
            if planar.is_empty() && !drawn.is_empty() { (Vec::new(), Vec::new()) } else { entities(sk, &json!({"entities": planar}), cmd)? };
        let c = if p.get("center").is_some() { point_or_ref(sk, p, "center", cmd)? } else { Vec2::ZERO };
        let rot = rotate(c, ang);
        let f = move |q: Vec2| rot(q) + t;
        // A copied text is a new one of its own; one moved inside a closed group moves with its group.
        let (links, _) = if copy { take_all_texts(sk, &planar, &mut cs, &mut ps) } else { take_texts(sk, &planar, &mut cs, &mut ps) };
        // The points picked on their own (not as part of a picked curve): off the plane they
        // move too, each by itself.
        let own: Vec<usize> = ps.iter().copied().filter(|q| !cs.iter().any(|c| sk.curves.get(*c).is_some_and(|c| c.kind.uses(*q)))).collect();
        let point_ids = |sk: &Sketch, qs: &[usize]| qs.iter().filter_map(|q| sk.points.get(*q).map(|x| x.id.clone())).collect::<Vec<_>>();
        // A pick of a group member moves the whole group once. A copy of a whole group is a new
        // group of its own, with an axis of its own; a copy of part of one is plain geometry.
        let groups = if copy { whole_groups(sk, &mut cs, &links) } else { with_groups(sk, &mut cs, &mut ps, true) };
        if copy {
            let mut seen = std::collections::BTreeSet::new();
            let originals: Vec<usize> = cs.iter().copied().filter(|c| seen.insert(*c)).collect();
            let (mut m, map) = copy_through(sk, &cs, &ps, &f, false, &|_| false, 1.0)?;
            let mut text_curves: Vec<usize> = Vec::new();
            let mut copied_texts: Vec<(String, Vec<usize>)> = Vec::new();
            for link in links {
                let copied_path = sk
                    .link(&link)
                    .and_then(|l| match &l.source {
                        solidcraft_sketch::LinkSource::Text { style, .. } => style.path.as_deref(),
                        _ => None,
                    })
                    .and_then(|pid| sk.curve_index(pid))
                    .and_then(|pi| originals.iter().position(|&o| o == pi))
                    .and_then(|k| m.get(k))
                    .and_then(|&ci| sk.curves.get(ci))
                    .map(|cu| cu.id.clone());
                let construction: Vec<bool> = sk.link_curves(&link).into_iter().filter_map(|i| sk.curves.get(i).map(|c| c.construction)).collect();
                let group = sk.groups.iter().find(|g| groups.contains(&g.id) && g.texts.iter().any(|t| t.link == link));
                let grouped = group.is_some();
                let frame = group.and_then(|g| sk.group_axis_pose(&g.axis)).map(|(origin, axis_angle)| (f(origin), axis_angle + ang));
                let target = super::sketch_create::TextTarget::Copy { path: copied_path, grouped, frame };
                let new_cs = super::sketch_create::transform_text(sk, cmd, &link, &f, ang, 1.0, target)?;
                for (&index, construction) in new_cs.iter().zip(construction) {
                    if let Some(curve) = sk.curves.get_mut(index) {
                        curve.construction = construction;
                    }
                }
                text_curves.extend(new_cs.iter().copied());
                copied_texts.push((link, new_cs));
            }
            copy_groups(sk, &groups, &originals, &m, &copied_texts, &f, ang)?;
            m.extend(text_curves);
            let copies: Vec<usize> = own.iter().filter_map(|q| map.iter().find(|(old, _)| old == q).map(|(_, new)| *new)).collect();
            let ids = ids_of(sk, &m);
            // Drawn copies are already 3D: they go `z` up along the normal, and their ids are
            // returned apart from the plane ids (which lift turns into drawn curves).
            let mut drawn_ids = Vec::new();
            for (wire, plane) in &drawn {
                let carry = |q: cad_values::Vec3| plane.to_world(f(plane.to_local(q))) + plane.normal() * (plane.height(q) + z);
                if wire.fit.is_empty() {
                    // An exact curve (a circle taken off the plane) is copied exact, with an id of its own.
                    let mut copy = wire.clone();
                    copy.id = sk.fresh("w")?;
                    super::sketch_3d::carry_exact(&mut copy, cmd, carry)?;
                    drawn_ids.push(copy.id.clone());
                    sk.wires.push(copy);
                    continue;
                }
                let fit: Vec<_> = wire.fit.iter().map(|&q| carry(q)).collect();
                let id = match (wire.arc, wire.control) {
                    (Some(_), _) => sk.add_drawn_arc_in(&fit, wire.space)?,
                    (None, Some(control)) => sk.add_drawn_control_in(&fit, control.degree, wire.space)?,
                    (None, None) => sk.add_drawn_wire_in(&fit, wire.space)?,
                };
                if let Some(copy) = sk.wires.last_mut() {
                    copy.ink_diameter = wire.ink_diameter;
                    copy.ink_color = wire.ink_color;
                }
                drawn_ids.push(id);
            }
            // Copied 3D curves are joined where they meet, as drawn ones are (#10608).
            if let Some(target) = target.filter(|_| drawn.iter().any(|(wire, _)| wire.ink_diameter.is_none())) {
                super::sketch_3d::join_in(sk, doc, target, &drawn_ids)?;
            }
            return Ok((ids, point_ids(sk, &copies), drawn_ids));
        }
        let picked = (cs.clone(), ps.clone());
        with_ellipse_axes(sk, &mut cs);
        if z == 0.0 {
            cs.extend(sk.pattern_rounds_of(&cs));
        }
        let mut groups = groups;
        groups.extend(with_groups(sk, &mut cs, &mut ps, true));
        let mut text_curves = Vec::new();
        for link in links {
            text_curves.extend(super::sketch_create::move_text(sk, &link, t, ang, c)?);
        }
        let riding = riders(sk, &involved_points(sk, &cs, &ps));
        ps.extend(riding);
        let held = holding(sk, &involved_points(sk, &cs, &ps), false);
        let elsewhere = !text_curves.is_empty() || !moved_drawn.is_empty();
        let turned = turned_patterns(sk, &cs, &ps, ang);
        let stayed = transform_in_place(sk, &cs, &ps, (&picked.0, &picked.1), &f, 1.0, elsewhere, cmd)?;
        if !sk.sync_group_sources() {
            return Err(bad(cmd, "group pose or size would be out of range"));
        }
        turn_patterns(sk, turned)?;
        // Broken external holds must not make the rectangle's replacement relations look redundant.
        released = release_broken(sk, &held);
        if rotate_constraints {
            let moved = involved_points(sk, &cs, &ps);
            let before: Vec<String> = sk.constraints.iter().map(|c| c.id.clone()).collect();
            added = rotate_axis_constraints(sk, doc, &moved, ang)?;
            sk.hold_added(&groups, &before);
        }
        cs.extend(text_curves);
        let (mut ids, mut own) = (ids_of(sk, &cs), point_ids(sk, &own));
        if let Some(stayed) = stayed {
            ids.retain(|id| !stayed.ids.contains(id));
            own.retain(|id| !stayed.ids.contains(id));
            warning = Some(stayed.warning);
        }
        Ok((ids, own, Vec::new()))
    })?;
    let (out, moved_points, drawn_copies) = out;
    s.doc_mut().prune_model_params();
    if z != 0.0 {
        // Off the plane: what moved (or its copy) becomes drawn 3D curves `z` along the normal.
        let id = sketch_store::target(s, p, cmd)?;
        let n = s.world_state()?.sketch(id).map(|ss| ss.plane.normal()).ok_or_else(|| bad(cmd, "the sketch has no plane"))?;
        let (mut wires, info) = super::sketch_3d::lift(s, p, cmd, &out, &moved_points, n * z)?;
        wires.extend(drawn_copies);
        wires.extend(moved_ids);
        return reply(
            cmd,
            MoveResult {
                curves: wires,
                released,
                added,
                promoted: None,
                removed_constraints: None,
                sketch: info,
                created: None,
                warning,
                param_warnings: Vec::new(),
            },
        );
    }
    let curves: Vec<String> = out.into_iter().chain(drawn_copies).chain(moved_ids).collect();
    reply(
        cmd,
        MoveResult {
            curves,
            released,
            added,
            promoted: None,
            removed_constraints: None,
            sketch: info,
            created: None,
            warning,
            param_warnings: Vec::new(),
        },
    )
}

/// [`take_all_texts`], but for the texts in a closed group: those move, turn and scale with it.
fn take_texts(sk: &Sketch, picked: &[String], cs: &mut Vec<usize>, ps: &mut Vec<usize>) -> (Vec<String>, Vec<usize>) {
    let alone: Vec<String> = picked.iter().filter(|entity| sk.closed_group_with(entity).is_none()).cloned().collect();
    take_all_texts(sk, &alone, cs, ps)
}

/// The texts that `picked` names, by any of their outline curves or points, and all their points.
/// Their geometry is taken out of `cs` and `ps`: a text is transformed as a unit, from its source.
fn take_all_texts(sk: &Sketch, picked: &[String], cs: &mut Vec<usize>, ps: &mut Vec<usize>) -> (Vec<String>, Vec<usize>) {
    let mut links: Vec<String> = Vec::new();
    for entity in picked {
        if let Some(link) = super::sketch_create::text_link(sk, entity)
            && !links.iter().any(|old| old == link)
        {
            links.push(link.to_owned());
        }
    }
    cs.retain(|&i| !sk.curves.get(i).and_then(|c| c.link.as_ref()).is_some_and(|link| links.contains(link)));
    ps.retain(|&i| !sk.points.get(i).and_then(|p| p.link.as_ref()).is_some_and(|link| links.contains(link)));
    let points = sk.points.iter().enumerate().filter(|(_, p)| p.link.as_ref().is_some_and(|link| links.contains(link))).map(|(i, _)| i).collect();
    (links, points)
}

/// Scale, turn and move the entities in one step: scaled about `center` (by `scale_x` and
/// `scale_y` along the sketch's axes when they differ), then turned about it, then moved by
/// `translate`.
fn transform(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.transform";
    let factor = |key: &str, default: f64| match p.get(key) {
        Some(v) => v.as_f64().filter(|k| scale_in_range(*k)).ok_or_else(|| bad(cmd, scale_problem(key, Some(v)))),
        None => Ok(default),
    };
    let k = factor("factor", 1.0)?;
    let (sx, sy) = (factor("scale_x", k)?, factor("scale_y", k)?);
    // Equal factors are an ordinary scale, whichever keys gave them.
    let stretched = sx != sy;
    let k = if stretched { 1.0 } else { sx };
    let ang = match p.get("angle") {
        Some(v) => v.as_f64().filter(|a| a.is_finite()).ok_or_else(|| bad(cmd, "`angle` must be a number (degrees)"))?.to_radians(),
        None => 0.0,
    };
    let t = if p.get("translate").is_some() { req_move2(cmd, p, "translate")? } else { Vec2::ZERO };
    let mut released = Vec::new();
    let mut warning = None;
    let (out, info) = edit(s, p, cmd, false, |sk, doc| {
        let (mut cs, mut ps) = entities(sk, p, cmd)?;
        let c = if p.get("center").is_some() { point_or_ref(sk, p, "center", cmd)? } else { Vec2::ZERO };
        let rot = rotate(c, ang);
        let f = move |q: Vec2| {
            let d = q - c;
            rot(c + Vec2::new(d.x * sx, d.y * sy)) + t
        };
        // A text's outline points follow its source: the text turns, scales and moves as a
        // unit, as Move turns it, instead of its points being refused as projected (#17315).
        let (links, text_points) = take_texts(sk, &string_list(cmd, p, "entities")?, &mut cs, &mut ps);
        if stretched && !links.is_empty() {
            return Err(bad(cmd, "a different width and height cannot keep a text; scale it evenly with `factor`"));
        }
        let picked = (cs.clone(), ps.clone());
        let mut groups = with_groups(sk, &mut cs, &mut ps, true);
        with_ellipse_axes(sk, &mut cs);
        // The rounds of a pattern's original go with its lines. A stretch can't keep them round,
        // so there they keep their size and are fitted to the stretched corner below.
        let mut rounds = sk.pattern_rounds_of(&cs);
        if !stretched {
            cs.append(&mut rounds);
        }
        groups.extend(with_groups(sk, &mut cs, &mut ps, true));
        let riding = riders(sk, &involved_points(sk, &cs, &ps));
        ps.extend(riding);
        let (mut ellipses, mut centres) = (Vec::new(), Vec::new());
        if stretched {
            let corners = if rounds.is_empty() { Vec::new() } else { sk.pattern_corners_of(&[cs.as_slice(), rounds.as_slice()].concat()) };
            refuse_stretch(sk, &cs, &ps, &groups, (&corners, &rounds), cmd)?;
            (ellipses, centres) = stretch_round_curves(sk, &cs, &mut released)?;
            ps.extend(centres.iter().copied());
            ps.extend(corners);
        }
        // As Move does (#2980): what ties the picked geometry to what stays and no longer holds
        // after the turn is let go, else the solve drags the shape back and bends it (#15697).
        // A text's points move with it. What holds is read before the text is placed.
        let held = holding(sk, &[involved_points(sk, &cs, &ps), text_points.clone()].concat(), stretched);
        let mut text_curves = Vec::new();
        for link in links {
            text_curves.extend(super::sketch_create::transform_text(sk, cmd, &link, &f, ang, k, super::sketch_create::TextTarget::InPlace)?);
        }
        let axes = stretched_ellipse_axes(sk, &ellipses, &f, cmd)?;
        let places = sk.pattern_round_places(&rounds);
        let turned = turned_patterns(sk, &cs, &ps, ang);
        let stayed = transform_in_place(sk, &cs, &ps, (&picked.0, &picked.1), &f, k, !text_curves.is_empty(), cmd)?;
        place_stretched_ellipses(sk, axes);
        sk.scale_group_lengths(&groups, k)?;
        if !sk.sync_group_sources() {
            return Err(bad(cmd, "group pose or size would be out of range"));
        }
        let moved = [involved_points(sk, &cs, &ps), text_points].concat();
        let before: Vec<String> = sk.constraints.iter().map(|c| c.id.clone()).collect();
        turn_patterns(sk, turned)?;
        let _ = rotate_axis_constraints(sk, doc, &moved, ang)?;
        sk.hold_added(&groups, &before);
        scale_dimensions(sk, doc, &cs, &moved, k)?;
        if !places.is_empty() {
            sk.settle_pattern_rounds(&places).map_err(|e| bad(cmd, e.to_string()))?;
        }
        released.extend(release_broken(sk, &held));
        sk.settle_pattern_rounds(&[]).map_err(|e| bad(cmd, e.to_string()))?;
        // An arc's centre or a fit spline's inner point that nothing uses any more goes with the
        // curve it was part of.
        if !centres.is_empty() {
            let used: std::collections::BTreeSet<usize> =
                sk.curves.iter().flat_map(|c| c.kind.point_ids()).chain(sk.constraints.iter().flat_map(|c| sk.constraint_points(&c.kind))).collect();
            let lone: Vec<usize> = centres.into_iter().filter(|q| !used.contains(q)).collect();
            sk.remove_points(&lone);
        }
        cs.extend(text_curves);
        let mut ids = ids_of(sk, &cs);
        if let Some(stayed) = stayed {
            ids.retain(|id| !stayed.ids.contains(id));
            warning = Some(stayed.warning);
        }
        Ok(ids)
    })?;
    s.doc_mut().prune_model_params();
    reply(cmd, TransformResult { curves: out, released, sketch: info, warning, param_warnings: Vec::new() })
}

/// A different width and height cannot keep a group's captured shape or a driving dimension
/// inside the selection: refused, naming which, before anything changes. A circle left out of
/// the selection keeps its radius wherever its centre goes, so its size is not inside. A pattern
/// original's cut `corners` go along too, but its `rounds` there keep their size, and so do the
/// dimensions on them.
fn refuse_stretch(sk: &Sketch, cs: &[usize], ps: &[usize], groups: &[String], (corners, rounds): (&[usize], &[usize]), cmd: &str) -> Result<()> {
    let moving = involved_points(sk, cs, ps);
    let fitted = involved_points(sk, rounds, &[]);
    let inside = |pts: &[usize]| {
        pts.iter().all(|q| moving.contains(q))
            || (pts.iter().all(|q| moving.contains(q) || corners.contains(q)) && !pts.iter().any(|q| fitted.contains(q)))
    };
    let unpicked_circle = |l: usize| !cs.contains(&l) && matches!(sk.curves.get(l).map(|x| &x.kind), Some(CurveKind::Circle { .. }));
    let dimension = sk.constraints.iter().find(|c| {
        let pts = sk.constraint_points(&c.kind);
        let kept = matches!(c.kind, ConstraintKind::Radius { c: l, .. } | ConstraintKind::Diameter { c: l, .. } if unpicked_circle(l));
        !c.driven && c.kind.is_dimension() && !kept && !pts.is_empty() && inside(&pts)
    });
    let what = match (groups.first(), dimension) {
        (Some(g), _) => format!("the group `{g}` its shape"),
        (None, Some(c)) => format!("the dimension `{}`", c.id),
        (None, None) => return Ok(()),
    };
    Err(bad(cmd, format!("a different width and height cannot keep {what}; scale it evenly with `factor`")))
}

/// Before a stretch (a different width and height): every arc of `cs` becomes the exact rational
/// spline it is, which the stretch then keeps exact, every circle an ellipse, and every fit spline
/// of one open piece the exact control spline it is (its fit points' chord lengths would change,
/// and the curve through the stretched points with them). Constraints naming those arcs or circles as curves (a
/// tangency, an equal radius) are let go into `released`. Returns each ellipse with its centre and
/// two conjugate half axes before the stretch (for [`stretched_ellipse_axes`]), and the points
/// the curves no longer use: the arcs' former centres and the fit splines' inner points.
#[allow(clippy::type_complexity)]
fn stretch_round_curves(sk: &mut Sketch, cs: &[usize], released: &mut Vec<Value>) -> Result<(Vec<(usize, Vec2, Vec2, Vec2)>, Vec<usize>)> {
    let (mut ellipses, mut centres, mut changed) = (Vec::new(), Vec::new(), std::collections::BTreeSet::new());
    for &i in cs {
        let Some(kind) = sk.curves.get(i).map(|c| c.kind.clone()) else { continue };
        let pos = |sk: &Sketch, q: usize| sk.point(q).unwrap_or_default();
        match kind {
            CurveKind::Arc { c, a, b } => {
                let (control, nurbs) = solidcraft_sketch::arc_nurbs(pos(sk, c), pos(sk, a), pos(sk, b));
                let last = control.len().saturating_sub(1);
                let mut pts = Vec::with_capacity(control.len());
                for (n, q) in control.into_iter().enumerate() {
                    pts.push(match n {
                        0 => a,
                        n if n == last => b,
                        _ => sk.add_point(q, None)?,
                    });
                }
                if let Some(curve) = sk.curves.get_mut(i) {
                    curve.kind = CurveKind::Spline { pts, control: true, degree: 2, periodic: false, nurbs: Some(nurbs), handles: Vec::new() };
                }
                centres.push(c);
                changed.insert(i);
            }
            CurveKind::Circle { c, r } => {
                let o = pos(sk, c);
                let m = sk.add_point(o + Vec2::new(r, 0.0), None)?;
                if let Some(curve) = sk.curves.get_mut(i) {
                    curve.kind = CurveKind::Ellipse { c, m, r };
                }
                ellipses.push((i, o, Vec2::new(r, 0.0), Vec2::new(0.0, r)));
                changed.insert(i);
            }
            // An open fit spline of one piece becomes its exact control spline: the ends stay the
            // ends, a spline stays a spline, so its constraints keep their meaning. A closed one,
            // one with tangent handles or of more pieces moves its fit points and handles, as
            // before the stretch kept shapes exact.
            CurveKind::Spline { pts, control: false, periodic, handles, .. } => {
                let fit: Vec<Vec2> = pts.iter().map(|&q| pos(sk, q)).collect();
                let pieces = if periodic || !handles.is_empty() {
                    Vec::new()
                } else {
                    solidcraft_sketch::Nurbs::from_fit_points(&fit, false).unwrap_or_default()
                };
                let ([(control, nurbs)], [first, .., last]) = (pieces.as_slice(), pts.as_slice()) else { continue };
                let end = control.len().saturating_sub(1);
                let mut controls = Vec::with_capacity(control.len());
                for (n, q) in control.iter().enumerate() {
                    controls.push(match n {
                        0 => *first,
                        n if n == end => *last,
                        _ => sk.add_point(*q, None)?,
                    });
                }
                centres.extend(pts.iter().filter(|q| *q != first && *q != last));
                if let Some(curve) = sk.curves.get_mut(i) {
                    curve.kind = CurveKind::Spline {
                        pts: controls,
                        control: true,
                        degree: 3,
                        periodic: false,
                        nurbs: Some(nurbs.clone()),
                        handles: Vec::new(),
                    };
                }
            }
            // An ellipse stays one: its constraints keep their meaning.
            CurveKind::Ellipse { c, m, r } => {
                let major = pos(sk, m) - pos(sk, c);
                let len = major.len().max(1e-12);
                ellipses.push((i, pos(sk, c), major, Vec2::new(-major.y, major.x) * (r / len)));
            }
            _ => {}
        }
    }
    sk.constraints.retain(|k| {
        let names = k.kind.indices().1.iter().any(|l| changed.contains(l));
        if names {
            released.push(json!({"id": k.id, "kind": k.kind.name()}));
        }
        !names
    });
    Ok((ellipses, centres))
}

/// Before a stretch: each ellipse of `ellipses` (centre and conjugate half axes before it) gets
/// the minor radius and the major axis end of its image through `f`, and its axis lines' ends
/// follow: returned as the ellipse, its radius and where each of those points goes. The major
/// axis can swap with the minor one, so a point held fixed or projected that this would move
/// refuses the stretch, as [`transform_in_place`] refuses one `f` moves.
#[allow(clippy::type_complexity)]
fn stretched_ellipse_axes(
    sk: &Sketch,
    ellipses: &[(usize, Vec2, Vec2, Vec2)],
    f: &dyn Fn(Vec2) -> Vec2,
    cmd: &str,
) -> Result<Vec<(usize, f64, Vec<(usize, Vec2)>)>> {
    let mut out = Vec::with_capacity(ellipses.len());
    for &(i, o, u, v) in ellipses {
        let Some(CurveKind::Ellipse { m, .. }) = sk.curves.get(i).map(|x| &x.kind) else { continue };
        let c = f(o);
        let axes = sk.ellipse_axis_lines(i);
        let minor_line = axes.and_then(|(_, minor)| minor);
        // Each end of the minor axis keeps its side.
        let toward = minor_line.and_then(|(_, a, _)| sk.point(a)).map_or(Vec2::ZERO, |q| f(q) - c);
        let (major, minor) = solidcraft_sketch::ellipse_axes(f(o + u) - c, f(o + v) - c, toward);
        let mut at = vec![(*m, c + major)];
        if let Some((Some((_, other)), _)) = axes {
            at.push((other, c - major));
        }
        if let Some((_, a, b)) = minor_line {
            at.extend([(a, c + minor), (b, c - minor)]);
        }
        for &(q, to) in &at {
            if let Some(x) = sk.points.get(q)
                && (x.fixed || x.link.is_some())
                && x.pos.dist(to) > TOL
            {
                return Err(held_point_refusal(x, cmd));
            }
        }
        out.push((i, minor.len(), at));
    }
    Ok(out)
}

/// After a stretch: each ellipse takes the radius and its points the places
/// [`stretched_ellipse_axes`] found.
fn place_stretched_ellipses(sk: &mut Sketch, axes: Vec<(usize, f64, Vec<(usize, Vec2)>)>) {
    for (i, radius, at) in axes {
        if let Some(CurveKind::Ellipse { r, .. }) = sk.curves.get_mut(i).map(|x| &mut x.kind) {
            *r = radius;
        }
        for (q, to) in at {
            if let Some(x) = sk.points.get_mut(q) {
                x.pos = to;
            }
        }
    }
}

/// Whether the originals and every copy of `pattern` are among `curves` and `points`.
fn whole_pattern_in(sk: &Sketch, pattern: &solidcraft_sketch::SketchPattern, curves: &[usize], points: &[usize]) -> bool {
    !pattern.instances.is_empty()
        && pattern
            .entities
            .iter()
            .all(|id| sk.curve_index(id).is_some_and(|ci| curves.contains(&ci)) || sk.point_index(id).is_some_and(|pi| points.contains(&pi)))
        && pattern.instances.iter().all(|inst| {
            inst.curves.iter().all(|id| sk.curve_index(id).is_some_and(|ci| curves.contains(&ci)))
                && inst.points.iter().all(|(_, q)| sk.point_index(q).is_some_and(|pi| points.contains(&pi)))
        })
}

/// The driving lengths wholly inside a transformed selection scale with it. Keep formulas
/// tied to their user parameters, and compensate references between scaled dimensions so a
/// dimension such as `d1 / 2` does not get the factor twice.
fn scale_dimensions(sk: &mut Sketch, doc: &mut solidcraft_doc::Document, curves: &[usize], points: &[usize], factor: f64) -> Result<()> {
    if factor == 1.0 {
        return Ok(());
    }
    let selected: Vec<usize> = sk
        .constraints
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            if c.driven || !c.kind.is_dimension() || c.kind.is_angle() {
                return false;
            }
            if let ConstraintKind::PatternSpacing { pattern, .. } = &c.kind {
                // `sync_group_sources` already scaled unparameterized carried pattern spacings.
                if c.param.is_none() && sk.is_closed_group_pattern(pattern) {
                    return false;
                }
                return sk.patterns.iter().find(|p| p.id == *pattern).is_some_and(|pat| whole_pattern_in(sk, pat, curves, points));
            }
            let pts = sk.constraint_points(&c.kind);
            !pts.is_empty()
                && pts.iter().all(|p| points.contains(p))
                // A circle's centre may move with another curve while its radius stays put.
                && c.kind.indices().1.iter().all(|i| {
                    curves.contains(i)
                        || !matches!(sk.curves.get(*i).map(|c| &c.kind), Some(CurveKind::Circle { .. } | CurveKind::Ellipse { .. }))
                })
        })
        .map(|(i, _)| i)
        .collect();
    let mut expressions = std::collections::BTreeMap::new();
    for i in selected {
        let Some(c) = sk.constraints.get_mut(i) else { continue };
        if let Some(value) = c.kind.value() {
            c.kind.set_value(value * factor);
        }
        if let Some(name) = &c.param
            && let Some(param) = doc.param(name)
        {
            let expression = if solidcraft_doc::expr::references(&param.expr).is_empty() {
                format!("{} mm", doc.eval(name, solidcraft_doc::expr::Kind::Length)? * factor)
            } else {
                format!("({}) * {factor}", solidcraft_doc::expr::without_formula_marker(&param.expr))
            };
            expressions.insert(name.clone(), expression);
        }
    }
    let before = doc.param_values().0;
    for (name, mut expression) in expressions.clone() {
        for reference in solidcraft_doc::expr::references(&expression) {
            if expressions.contains_key(&reference) {
                expression = solidcraft_doc::expr::rename_reference(&expression, &reference, &format!("({reference} / {factor})"));
            }
        }
        doc.set_param(&name, &expression, None, None)?;
    }
    scale_pattern_lengths(sk, doc, (curves, points), factor, (&expressions, &before))
}

/// The lengths of a rectangular pattern that no spacing dimension holds scale with it when its
/// originals and all its copies are in the selection: an extent, a list of spacings, and the
/// spacing that goes with an extent. `dimensions` are the parameters [`scale_dimensions`] scaled and
/// `before` the values all had until then, so a length that reads one, through other parameters
/// too, does not get the factor twice. A closed group scales the patterns it carries itself.
fn scale_pattern_lengths(
    sk: &mut Sketch,
    doc: &solidcraft_doc::Document,
    (curves, points): (&[usize], &[usize]),
    factor: f64,
    (dimensions, before): (&std::collections::BTreeMap<String, String>, &std::collections::BTreeMap<String, solidcraft_doc::expr::Value>),
) -> Result<()> {
    let after = doc.param_values().0;
    let whole: Vec<usize> = sk
        .patterns
        .iter()
        .enumerate()
        .filter(|(_, p)| !sk.is_closed_group_pattern(&p.id) && !sk.pattern_has_open_seed_group(p) && whole_pattern_in(sk, p, curves, points))
        .map(|(i, _)| i)
        .collect();
    let value = |values: &std::collections::BTreeMap<String, solidcraft_doc::expr::Value>, expression: &str| {
        let text = solidcraft_doc::expr::without_formula_marker(expression);
        let known = |name: &str| values.get(name).copied().ok_or_else(|| solidcraft_doc::DocError::Expr(format!("unknown parameter `{name}`")));
        solidcraft_doc::expr::eval_with(text, &known).ok().map(|v| v.v)
    };
    let length = |expression: &str| {
        let want = value(before, expression).map(|v| v * factor);
        let holds = |text: &str| want.zip(value(&after, text)).is_some_and(|(want, now)| (now - want).abs() <= 1e-9 * want.abs());
        // It reads only what has been scaled: it gives the scaled length as it is.
        if !solidcraft_doc::expr::references(expression).is_empty() && holds(expression) {
            return expression.to_string();
        }
        let mut scaled = scaled_length(expression, factor);
        for name in solidcraft_doc::expr::references(&scaled) {
            if dimensions.contains_key(&name) {
                scaled = solidcraft_doc::expr::rename_reference(&scaled, &name, &format!("({name} / {factor})"));
            }
        }
        // A parameter between (`w = d1 + 5 mm`) took a part of the factor: what is missing is added.
        match want.zip(value(&after, &scaled)) {
            Some((want, now)) if !holds(&scaled) && (want / now).is_finite() => format!("({scaled}) * {}", want / now),
            _ => scaled,
        }
    };
    for index in whole {
        let Some(pattern) = sk.patterns.get(index) else { continue };
        let (mut kind, mut expressions) = (pattern.kind.clone(), pattern.expressions.clone());
        let dimensioned = [false, true].map(|second| {
            sk.constraints
                .iter()
                .any(|c| matches!(&c.kind, ConstraintKind::PatternSpacing { pattern: id, second: s, .. } if *id == pattern.id && *s == second))
        });
        let SketchPatternKind::Rectangular { count, count2, spacing, spacing2, .. } = &mut kind else { continue };
        // A spacing dimension of every direction with a copy along it: those have been scaled.
        if [*count > 1, *count2 > 1].into_iter().zip(dimensioned).all(|(steps, dimensioned)| dimensioned || !steps) {
            continue;
        }
        for ((value, key), dimensioned) in [(spacing, "spacing"), (spacing2, "spacing2")].into_iter().zip(dimensioned) {
            if !dimensioned {
                *value *= factor;
            }
            if let Some(expression) = expressions.get_mut(key) {
                *expression = length(expression.as_str());
            }
        }
        for expression in kind.row_expressions_mut() {
            *expression = length(expression.as_str());
        }
        // The counts and places the scaled lengths come to, as the pattern's own command finds them.
        solidcraft_doc::resolve_sketch_pattern_rows(&doc.param_values().0, &mut kind, &expressions)?;
        if let Some(slot) = sk.patterns.get_mut(index) {
            slot.expressions = expressions;
        }
        sk.update_pattern(index, kind)?;
    }
    Ok(())
}

/// A length expression times `factor`: a plain number keeps its unit, and a formula stays one.
fn scaled_length(expression: &str, factor: f64) -> String {
    let text = solidcraft_doc::expr::without_formula_marker(expression).trim();
    let (number, unit) = text.split_once(char::is_whitespace).map_or((text, ""), |(number, unit)| (number, unit.trim()));
    match number.parse::<f64>() {
        Ok(value) if value.is_finite() && matches!(unit, "" | "mm" | "cm" | "m" | "in" | "ft") => {
            let exact = value * factor;
            // Without the last digits' float noise, such as 7.700000000000001 for 7 times 1.1.
            let tidy = (exact * 1e9).round() / 1e9;
            let scaled = if (tidy - exact).abs() <= 1e-12 * exact.abs() { tidy } else { exact };
            format!("{scaled} {unit}").trim_end().to_string()
        }
        _ => format!("({text}) * {factor}"),
    }
}

/// The constraints that tie the points about to move to points that stay (a corner on the
/// origin, a distance to a line left behind) and hold now: their ids and type names. Constraints
/// among the moved points alone (a rectangle's sides, a line's typed angle) move with them and
/// are kept, unless `inside`: a stretch can break those too.
fn holding(sk: &Sketch, moved: &[usize], inside: bool) -> Vec<(String, &'static str)> {
    let held = sk.all_held_constraint_ids();
    sk.constraints
        .iter()
        .enumerate()
        .filter(|(_, c)| !held.contains(c.id.as_str()))
        .filter(|(_, c)| {
            let touched = sk.constraint_points(&c.kind);
            touched.iter().any(|q| moved.contains(q)) && (inside || touched.iter().any(|q| !moved.contains(q)))
        })
        .filter(|(ci, c)| solidcraft_sketch::constraint_residual(sk, *ci).is_some_and(|r| r <= broken_at(sk, &c.kind)))
        .map(|(_, c)| (c.id.clone(), c.kind.name()))
        .collect()
}

/// After a move: the constraints of `held` that no longer hold are let go. Kept, the solve
/// would pull the moved geometry back to what stays and bend it (#2980). Returns every
/// constraint of `held` the move let go, these and the origin holds the move itself dropped
/// (#5034), as `{id, kind}` for the status line to name them.
fn release_broken(sk: &mut Sketch, held: &[(String, &'static str)]) -> Vec<Value> {
    let broken: Vec<String> = sk
        .constraints
        .iter()
        .enumerate()
        .filter(|(_, c)| held.iter().any(|(id, _)| *id == c.id))
        .filter(|(ci, c)| solidcraft_sketch::constraint_residual(sk, *ci).is_some_and(|r| r > broken_at(sk, &c.kind)))
        .map(|(_, c)| c.id.clone())
        .collect();
    sk.constraints.retain(|c| !broken.contains(&c.id));
    held.iter().filter(|(id, _)| !sk.constraints.iter().any(|c| c.id == *id)).map(|(id, kind)| json!({"id": id, "kind": kind})).collect()
}

/// A residual above this is a constraint that doesn't hold. A distance is judged against the size
/// of the geometry the constraint itself touches, so a far-away point elsewhere in the sketch can't
/// hide a broken one; the sine or cosine between two lines has no length to scale by.
fn broken_at(sk: &Sketch, kind: &ConstraintKind) -> f64 {
    let direction_only = match *kind {
        ConstraintKind::Parallel { .. } | ConstraintKind::Perpendicular { .. } => true,
        ConstraintKind::Horizontal { l } | ConstraintKind::Vertical { l } => sk.curves.get(l).is_some_and(|c| c.infinite),
        _ => false,
    };
    if direction_only {
        return 1e-7;
    }
    1e-7 * sk.constraint_points(kind).iter().filter_map(|&q| sk.points.get(q)).map(|p| p.pos.len()).fold(1.0, f64::max)
}

fn scale(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.scale";
    let k =
        p.get("factor").and_then(Value::as_f64).filter(|k| scale_in_range(*k)).ok_or_else(|| bad(cmd, scale_problem("factor", p.get("factor"))))?;
    let mut warning = None;
    let (out, info) = edit(s, p, cmd, false, |sk, doc| {
        let (mut cs, mut ps) = entities(sk, p, cmd)?;
        let b = if p.get("base").is_some() { point_or_ref(sk, p, "base", cmd)? } else { Vec2::ZERO };
        let f = move |q: Vec2| b + (q - b) * k;
        // A text scales from its source, as Transform scales it, instead of its outline points
        // being refused as projected.
        let (links, text_points) = take_texts(sk, &string_list(cmd, p, "entities")?, &mut cs, &mut ps);
        let picked = (cs.clone(), ps.clone());
        let mut groups = with_groups(sk, &mut cs, &mut ps, true);
        with_ellipse_axes(sk, &mut cs);
        cs.extend(sk.pattern_rounds_of(&cs));
        groups.extend(with_groups(sk, &mut cs, &mut ps, true));
        // A constraint tying the selection to a point that stays (a fillet's virtual corner on
        // the curves' extensions, the sketch origin) is let go when the scale moves the selection
        // away from it, else the solve bends the profile back toward it (#16611).
        // A text's points move with it. What holds is read before the text is placed.
        let held = holding(sk, &[involved_points(sk, &cs, &ps), text_points.clone()].concat(), false);
        let mut text_curves = Vec::new();
        for link in links {
            text_curves.extend(super::sketch_create::transform_text(sk, cmd, &link, &f, 0.0, k, super::sketch_create::TextTarget::InPlace)?);
        }
        let stayed = transform_in_place(sk, &cs, &ps, (&picked.0, &picked.1), &f, k, !text_curves.is_empty(), cmd)?;
        sk.scale_group_lengths(&groups, k)?;
        if !sk.sync_group_sources() {
            return Err(bad(cmd, "group pose or size would be out of range"));
        }
        // The dimensions go with the geometry, else the solve pulls it back to the old sizes (#14411).
        let moved = [involved_points(sk, &cs, &ps), text_points].concat();
        scale_dimensions(sk, doc, &cs, &moved, k)?;
        release_broken(sk, &held);
        sk.settle_pattern_rounds(&[]).map_err(|e| bad(cmd, e.to_string()))?;
        cs.extend(text_curves);
        let mut ids = ids_of(sk, &cs);
        if let Some(stayed) = stayed {
            ids.retain(|id| !stayed.ids.contains(id));
            warning = Some(stayed.warning);
        }
        Ok(ids)
    })?;
    s.doc_mut().prune_model_params();
    reply(cmd, ScaleResult { curves: out, sketch: info, warning, param_warnings: Vec::new() })
}

#[cfg(test)]
#[path = "sketch_modify_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "sketch_robust_tests.rs"]
mod robust_tests;

#[cfg(test)]
#[path = "sketch_corner_tests.rs"]
mod corner_tests;

#[cfg(test)]
#[path = "sketch_trim_dry_run_tests.rs"]
mod trim_dry_run_tests;
