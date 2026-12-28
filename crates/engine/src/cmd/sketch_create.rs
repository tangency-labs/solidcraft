//! More sketch creation tools: midpoint line, tangent arc, tangent circles, center-point and
//! arc slots.

use cad_geom::arc_start::ArcStart;
use cad_geom::det::DetMath;
use cad_values::Vec2;
use serde_json::{Value, json};
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{
    ConstraintKind, CurveKind, LinkKind, LinkSource, PointExprs, Shape, Sketch, TextAlign, TextExprs, TextStyle, TextVerticalAlign,
};

/// The style parameters of `sketch.text` and `sketch.edit_text`.
macro_rules! text_style_doc {
    () => {
        "bold?, italic?: bool (an installed family's bold or italic face; italic without one is slanted), align?: left|center|right (the lines against `at`, or along the path), vertical_align?: baseline|top|middle|bottom (the block of lines against `at` or the path: the first line's baseline (default), its capitals' tops, halfway between those and the last line's baseline, or the bottom of the last line's descenders), letter_spacing?: extra mm between letters, or an expression, line_spacing?: times the font's line distance (default 1), or an expression, path?: a curve id of the sketch the baseline follows (\"\": none; `at` and `angle` then do not place the text; the curve becomes construction, a guide the letters stand on), reverse?: bool (the other way along the path)"
    };
}

/// The `sketch` note of `sketch.text` and `sketch.edit_text`: unlike the shared note
/// (`sketch_target_doc!`), the text always goes into the sketch being edited.
macro_rules! text_sketch_doc {
    () => {
        "; sketch?: id or name (default: the sketch being edited): it only picks the sketch that the reply's `created` compares. The text always goes into the sketch being edited, so a sketch must be open"
    };
}

use super::sketch::{
    SlotPlaced, add_c, circumcircle, corner_arg, edit, edit_untied, ids_of, length_expr, mark_construction, place_point, placed_arg, req_parg_in,
    slot_parts, slot_width, slot_width_dimension,
};
use super::sketch_store;
use super::{CommandSpec, in_sketch};
use crate::params::{bad, num, req_vec2, str_, string_list, vec2_list};
use crate::schema::sketch_create::{
    ArcDirection, ArcSlotCenterParams, ArcSlotResult, ArcSlotThreePointParams, ArcTangentParams, BlendCurveParams, CenterlineParams, ConicParams,
    ControlKnotsSplineParams, ControlPointDegreeSplineParams, ControlPointSplineParams, DrawResult, EditTextParams, EditTextResult, EllipseParams,
    FitPointQuinticParams, FitPointSplineParams, InfiniteLineParams, LineTypeResult, MidpointLineParams, SegmentKind, SegmentKindParams,
    SegmentKindResult, SketchTextParams, SlotCenterPointParams, SplineChangeDegreeParams, SplineChangeDifferentiabilityParams,
    SplineControlPolygonParams, SplineConvertToFitPointParams, SplineConvertToPolynomialParams, SplineHandlesParams, SplineHandlesResult,
    SplineInsertPointParams, SplineInsertPointResult, SplineJoinParams, SplineParameterIntervalParams, SplineRemovePointParams,
    SplineRemovePointResult, SplineResetHandlesParams, SplineResetHandlesResult, SplineReverseParams, SplineReverseResult, SplineSplitParams,
    SplineSplitResult, TextChange, TextEditsResult, TextExpressions, TextResult, ThreeTangentCircleParams, ToleranceSplineParams,
    ToleranceSplineResult, TwoTangentCircleParams,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

#[cfg(test)]
#[path = "sketch_text_move_tests.rs"]
mod text_move_tests;

const MIDPOINT_LINE_CONTRACT: TypedContract<MidpointLineParams> = TypedContract::new();
const ARC_TANGENT_CONTRACT: TypedContract<ArcTangentParams> = TypedContract::new();
const SEGMENT_KIND_CONTRACT: TypedContract<SegmentKindParams> = TypedContract::new();
const TWO_TANGENT_CONTRACT: TypedContract<TwoTangentCircleParams> = TypedContract::new();
const THREE_TANGENT_CONTRACT: TypedContract<ThreeTangentCircleParams> = TypedContract::new();
const SLOT_CENTER_POINT_CONTRACT: TypedContract<SlotCenterPointParams> = TypedContract::new();
const ARC_SLOT_THREE_CONTRACT: TypedContract<ArcSlotThreePointParams> = TypedContract::new();
const ARC_SLOT_CENTER_CONTRACT: TypedContract<ArcSlotCenterParams> = TypedContract::new();
const ELLIPSE_CONTRACT: TypedContract<EllipseParams> = TypedContract::new();
const SPLINE_FIT_CONTRACT: TypedContract<FitPointSplineParams> = TypedContract::new();
const SPLINE_FIT5_CONTRACT: TypedContract<FitPointQuinticParams> = TypedContract::new();
const SPLINE_FIT_TOLERANCE_CONTRACT: TypedContract<ToleranceSplineParams> = TypedContract::new();
const SPLINE_CONTROL_CONTRACT: TypedContract<ControlPointSplineParams> = TypedContract::new();
const SPLINE_CONTROL_DEGREE_CONTRACT: TypedContract<ControlPointDegreeSplineParams> = TypedContract::new();
const SPLINE_KNOTS_CONTRACT: TypedContract<ControlKnotsSplineParams> = TypedContract::new();
const CONIC_CONTRACT: TypedContract<ConicParams> = TypedContract::new();
const BLEND_CONTRACT: TypedContract<BlendCurveParams> = TypedContract::new();
const CENTERLINE_CONTRACT: TypedContract<CenterlineParams> = TypedContract::new();
const INFINITE_CONTRACT: TypedContract<InfiniteLineParams> = TypedContract::new();
const TEXT_CONTRACT: TypedContract<SketchTextParams> = TypedContract::new();
const EDIT_TEXT_CONTRACT: TypedContract<EditTextParams> = TypedContract::new();
const SPLINE_REVERSE_CONTRACT: TypedContract<SplineReverseParams> = TypedContract::new();
const SPLINE_REMOVE_POINT_CONTRACT: TypedContract<SplineRemovePointParams> = TypedContract::new();
const SPLINE_SPLIT_CONTRACT: TypedContract<SplineSplitParams> = TypedContract::new();
const SPLINE_CONVERT_TO_FIT_POINT_CONTRACT: TypedContract<SplineConvertToFitPointParams> = TypedContract::new();
const SPLINE_CONVERT_TO_POLYNOMIAL_CONTRACT: TypedContract<SplineConvertToPolynomialParams> = TypedContract::new();
const SPLINE_CHANGE_DEGREE_CONTRACT: TypedContract<SplineChangeDegreeParams> = TypedContract::new();
const SPLINE_CHANGE_DIFFERENTIABILITY_CONTRACT: TypedContract<SplineChangeDifferentiabilityParams> = TypedContract::new();
const SPLINE_PARAMETER_INTERVAL_CONTRACT: TypedContract<SplineParameterIntervalParams> = TypedContract::new();
const SPLINE_JOIN_CONTRACT: TypedContract<SplineJoinParams> = TypedContract::new();
const SPLINE_INSERT_POINT_CONTRACT: TypedContract<SplineInsertPointParams> = TypedContract::new();
const SPLINE_CONTROL_POLYGON_CONTRACT: TypedContract<SplineControlPolygonParams> = TypedContract::new();
const SPLINE_HANDLES_CONTRACT: TypedContract<SplineHandlesParams> = TypedContract::new();
const SPLINE_RESET_HANDLES_CONTRACT: TypedContract<SplineResetHandlesParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("sketch.line.midpoint", "Midpoint Line", crate::checked!("sketch.line.midpoint", midpoint_line))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("line_mid")
        .enabled(in_sketch)
        .contract(&MIDPOINT_LINE_CONTRACT)
        .output(output_schema_for::<DrawResult>)
        .params(concat!("mid: [x,y], point ref or snap (\"mid:<line>\", \"on:<curve>:x,y\", model vertex/edge); end: [x,y]; construction?", sketch_target_doc!(), created_doc!())),
    CommandSpec::new("sketch.arc.tangent", "Tangent Arc", crate::checked!("sketch.arc.tangent", arc_tangent))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("arc_tangent")
        .enabled(in_sketch)
        .contract(&ARC_TANGENT_CONTRACT)
        .output(output_schema_for::<DrawResult>)
        .params(concat!(
        "start: end point of a line or arc (\"l1.end\"), end: [x,y] or an existing point's id (\"l2.start\": the arc ends on that point); curve?: the curve to be tangent to (default: the one ending at start), direction?: tangent (default) | left | right: how the arc leaves that curve; left and right start square to a line, a quarter turn to its left or right as it runs into start, held by a perpendicular constraint",
        sketch_target_doc!(),
        created_doc!()
    )),
    CommandSpec::new("sketch.line.segment_kind", "Switch Line and Arc", crate::checked!("sketch.line.segment_kind", segment_kind))
        .in_sketch_part()
        .icon("arc_tangent")
        .enabled(in_sketch)
        .noundo()
        .doc_only()
        .contract(&SEGMENT_KIND_CONTRACT)
        .output(output_schema_for::<SegmentKindResult>)
        .params("kind?: line | arc (default: the other of the two) → kind?, switched? (whether the window's Line tool switched): while the window's Line tool draws a chain with its option for arcs by pointer direction on, it draws that from here on, until switched again or the chain ends; a new chain starts with lines. Never edits the design: to draw such an arc, sketch.arc.tangent with direction"),
    CommandSpec::new("sketch.circle.two_tangent", "2-Tangent Circle", crate::checked!("sketch.circle.two_tangent", circle_tan_tan))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("circle_tt")
        .enabled(in_sketch)
        .contract(&TWO_TANGENT_CONTRACT)
        .output(output_schema_for::<DrawResult>)
        .params(concat!("curves: [two lines/circles/arcs], radius | diameter: expr, near: [x,y] (which of the solutions)", sketch_target_doc!(), created_doc!())),
    CommandSpec::new("sketch.circle.three_tangent", "3-Tangent Circle", crate::checked!("sketch.circle.three_tangent", circle_three_tan))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("circle_ttt")
        .enabled(in_sketch)
        .contract(&THREE_TANGENT_CONTRACT)
        .output(output_schema_for::<DrawResult>)
        .params(concat!("curves: [three lines/circles/arcs], near: [x,y] (which of the solutions)", sketch_target_doc!(), created_doc!())),
    CommandSpec::new("sketch.slot.center_point", "Center Point Slot", crate::checked!("sketch.slot.center_point", slot_center_point))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("slot_center")
        .enabled(in_sketch)
        .contract(&SLOT_CENTER_POINT_CONTRACT)
        .output(output_schema_for::<crate::schema::sketch_shapes::SlotResult>)
        .params(concat!("center: slot centre, end: one arc centre (a coordinate of either may be an expression over the design's parameters, such as [\"L/8\", 0]: the point is then fixed and follows them), width: number or expression (an expression naming a parameter is a dimension driven by it); returns centre_line and middle", sketch_target_doc!(), created_doc!())),
    CommandSpec::new("sketch.slot.arc_three_point", "Three Point Arc Slot", crate::checked!("sketch.slot.arc_three_point", arc_slot_three))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("arc_slot")
        .enabled(in_sketch)
        .contract(&ARC_SLOT_THREE_CONTRACT)
        .output(output_schema_for::<ArcSlotResult>)
        .params(concat!("start, through, end: points on the centre arc, width: number or expression (an expression naming a parameter is a dimension driven by it); returns centre_arc and middle", sketch_target_doc!(), created_doc!())),
    CommandSpec::new("sketch.slot.arc_center", "Center Point Arc Slot", crate::checked!("sketch.slot.arc_center", arc_slot_center))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("arc_slot_center")
        .enabled(in_sketch)
        .contract(&ARC_SLOT_CENTER_CONTRACT)
        .output(output_schema_for::<ArcSlotResult>)
        .params(concat!("center, start: centre arc start, end: direction of the centre arc end (counter-clockwise) or sweep: degrees (0 < sweep < 360), width: number or expression (an expression naming a parameter is a dimension driven by it); returns centre_arc and middle", sketch_target_doc!(), created_doc!())),
    CommandSpec::new("sketch.ellipse", "Ellipse", crate::checked!("sketch.ellipse", ellipse))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("ellipse")
        .enabled(in_sketch)
        .contract(&ELLIPSE_CONTRACT)
        .output(output_schema_for::<DrawResult>)
        .params(concat!(
        "center, major: end of the major axis [x,y] (a coordinate of either may be an expression over the design's parameters and the sketch's other points (\"p1.x\"): the point follows them), minor: a point the ellipse passes through on the minor side [x,y] | minor_radius: number or expression (an expression naming a parameter is a dimension driven by it). Also adds its major and minor axes as construction lines through the centre (their ends: the major end and the point opposite it, and the two ends of the minor axis on the ellipse), held by midpoint, perpendicular and point-on-curve constraints, so a half-axis is the distance from the centre to an axis end and an axis line's length is a full axis; axes?: bool (default true; false: the ellipse alone, as the Ellipse tool draws it with Draw ellipses with their axes off)",
        sketch_target_doc!(),
        created_doc!()
    )),
    CommandSpec::new("sketch.spline.fit_point", "Fit Point Spline", crate::checked!("sketch.spline.fit_point", spline_fit))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("spline")
        .enabled(in_sketch)
        .contract(&SPLINE_FIT_CONTRACT)
        .output(output_schema_for::<DrawResult>)
        .params(concat!("points: [[x,y] or point refs…] (2…500): the spline passes through them; each fit point has an editable tangent handle whose direction and length control curvature, periodic?: boolean (default false); periodic cubic fit closes smoothly through at least 3 distinct samples", sketch_target_doc!(), created_doc!())),
    CommandSpec::new("sketch.spline.fit_point_5", "Polynomial Fit Point Spline", crate::checked!("sketch.spline.fit_point_5", spline_fit5))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("spline")
        .enabled(in_sketch)
        .contract(&SPLINE_FIT5_CONTRACT)
        .output(output_schema_for::<DrawResult>)
        .params(concat!("points: [[x,y] or point refs] (2-500); differentiability?: 2-4 (default 2); derivative_handles?: visible handle-tip rows in derivative order, one per fit point, each tip [x,y]. Endpoint rows include tangent and acceleration; an interior row includes only visible low-order derivatives. Omit the field to use natural defaults. Each span is degree five", sketch_target_doc!(), created_doc!())),
    CommandSpec::new("sketch.spline.fit_tolerance", "Fit Spline Within Tolerance", crate::checked!("sketch.spline.fit_tolerance", spline_fit_tolerance))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("spline")
        .enabled(in_sketch)
        .contract(&SPLINE_FIT_TOLERANCE_CONTRACT)
        .output(output_schema_for::<ToleranceSplineResult>)
        .params(concat!(
            "points: [[x,y]…] (2…10000, plain coordinates, in order along the contour): one fit point spline through as few of them as keep every given point within the tolerance, as a contour from a computation needs (traced, scanned or generated; sketch.spline.fit_point takes at most 500 and passes through each). ",
            "tolerance?: mm (default 0.01, from 0.0001 to 10): how far any given point may stray from the spline. periodic?: boolean (default false): the contour closes smoothly (a closing repeat of the first point is dropped). ",
            "Returns the curve, how many of the given points it passes through and the largest deviation reached (mm); when even 500 spline points do not reach the tolerance it refuses, naming the deviation, as sketch.equation_curve does",
            sketch_target_doc!(),
            created_doc!()
        )),
    CommandSpec::new("sketch.spline.control_point", "Control Point Spline", crate::checked!("sketch.spline.control_point", spline_cv3))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("spline_cv")
        .enabled(in_sketch)
        .contract(&SPLINE_CONTROL_DEGREE_CONTRACT)
        .output(output_schema_for::<DrawResult>)
        .params(concat!("points: control points (2…500); degree?: whole number 1…9 (default 3, a cubic; fewer than degree + 1 points take the highest degree they allow); periodic?: boolean (default false): closes the control polygon into a loop (degree 3 to 9, at least degree + 1 points); control_polygon?: create selectable construction sides (default false)", sketch_target_doc!(), created_doc!())),
    CommandSpec::new("sketch.spline.control_point_5", "Control Point Spline (Degree 5)", crate::checked!("sketch.spline.control_point_5", spline_cv5))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("spline_cv")
        .enabled(in_sketch)
        .contract(&SPLINE_CONTROL_CONTRACT)
        .output(output_schema_for::<DrawResult>)
        .params(concat!("points: control points (2…500), degree 5; periodic?: boolean (default false): closes the control polygon into a loop (at least 6 points); control_polygon?: create selectable construction sides (default false)", sketch_target_doc!(), created_doc!())),
    CommandSpec::new("sketch.spline.control_knots", "Control Point Spline with Knots", crate::checked!("sketch.spline.control_knots", spline_knots))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("spline_cv")
        .enabled(in_sketch)
        .contract(&SPLINE_KNOTS_CONTRACT)
        .output(output_schema_for::<DrawResult>)
        .params(concat!("points: control points (2…500); degree: 1…9; knots: the clamped knot vector, points + degree + 1 non-decreasing numbers (the first and last degree + 1 equal to its ends, no interior knot more than degree times): the curve is exactly this B-spline, drawn and extruded as given; weights?: one positive number per point (none: all 1), with degree 2 only (a rational quadratic, exact as conics)", sketch_target_doc!(), created_doc!())),
    CommandSpec::new("sketch.spline.insert_point", "Add Spline Point", crate::checked!("sketch.spline.insert_point", spline_insert_point))
        .icon("spline")
        .enabled(in_sketch)
        .contract(&SPLINE_INSERT_POINT_CONTRACT)
        .output(output_schema_for::<SplineInsertPointResult>)
        .params(concat!("curve: fit point spline id, at: [x,y]: inserts a fit point at the nearest position on the curve; an interior insertion into an open spline keeps its exact geometry by splitting the parameter interval, and constraints on existing fit points stay. It is refused if exact preservation would move a fixed or constrained cubic tangent handle. Periodic cubic splines retain their closed span chain. end?: start|end: `at` becomes the spline's new first or last point instead, and the curve runs on to it (refused when that end is joined to other geometry). Control point splines take no new points yet. Returns point: the new point's id", sketch_target_doc!())),
    CommandSpec::new("sketch.spline.remove_point", "Remove Spline Point", crate::checked!("sketch.spline.remove_point", spline_remove_point))
        .icon("spline")
        .enabled(in_sketch)
        .contract(&SPLINE_REMOVE_POINT_CONTRACT)
        .output(output_schema_for::<SplineRemovePointResult>)
        .params(concat!("curve: spline id, point: one of its points (a point id, or the curve's start or end such as s1.end): the spline runs through (or over) its other points only, and the point goes with the constraints on it unless another curve uses it. Fit point, control point and closed splines. Refused for a closed spline's closing point, for an end joined to other geometry or held by a constraint, when fewer than 2 points would be left (3 on a closed spline), and for a projected, offset or patterned spline. Returns curve, point: the point's id, deleted: whether the point went too", sketch_target_doc!())),
    CommandSpec::new("sketch.spline.split", "Split Spline", crate::checked!("sketch.spline.split", spline_split))
        .icon("sketch_break")
        .enabled(in_sketch)
        .contract(&SPLINE_SPLIT_CONTRACT)
        .output(output_schema_for::<SplineSplitResult>)
        .params(concat!("curve: open fit-point spline id, point: an interior fit point id. Replaces the spline with two exact-curve halves that share that fit point and have separate derivative handles of every supported order. The first half keeps the original curve id. Returns curves: [first, second], point: the shared point id", sketch_target_doc!())),
    CommandSpec::new(
        "sketch.spline.convert_to_fit_point",
        "Convert to Polynomial Fit Point Spline",
        crate::checked!("sketch.spline.convert_to_fit_point", spline_convert_to_fit_point),
    )
    .icon("spline")
    .enabled(in_sketch)
    .contract(&SPLINE_CONVERT_TO_FIT_POINT_CONTRACT)
    .output(output_schema_for::<DrawResult>)
        .params(concat!("curve: an editable control-point spline with exact polynomial spans of degree at most 9. Converts it to one or more degree-five, seven or nine fit-point splines as needed to preserve each span exactly. The curve shape is preserved, but its source representation is discarded. Returns the resulting curve ids", sketch_target_doc!())),
    CommandSpec::new(
        "sketch.spline.convert_to_polynomial",
        "Convert to Polynomial Fit Point Spline",
        crate::checked!("sketch.spline.convert_to_polynomial", spline_convert_to_polynomial),
    )
    .icon("spline")
    .enabled(in_sketch)
    .contract(&SPLINE_CONVERT_TO_POLYNOMIAL_CONTRACT)
    .output(output_schema_for::<DrawResult>)
    .params(concat!("curve: an editable, open cubic fit-point spline. Converts its chord-scaled tangent handles to explicit derivatives and assigns chord-proportional parameter intervals while preserving the exact curve. Returns the curve id", sketch_target_doc!())),
    CommandSpec::new("sketch.spline.change_degree", "Change Spline Degree", crate::checked!("sketch.spline.change_degree", spline_change_degree))
        .icon("spline")
        .enabled(in_sketch)
        .contract(&SPLINE_CHANGE_DEGREE_CONTRACT)
        .output(output_schema_for::<DrawResult>)
        .params(concat!("curves: one or more editable polynomial fit-point spline ids; degree: 3, 5, 7 or 9. On a degree increase, fit points and tangents stay fixed; higher-order handles satisfy continuity and minimize coordinate-wise L1 movement of existing higher-order handles. Each higher-order handle coordinate stays within 20 times the largest absolute coordinate offset of an existing handle from its fit point. Differentiability is adjusted to keep as many handles visible as possible. Returns the curve ids", sketch_target_doc!())),
    CommandSpec::new(
        "sketch.spline.change_differentiability",
        "Change Differentiability",
        crate::checked!("sketch.spline.change_differentiability", spline_change_differentiability),
    )
    .icon("spline")
    .enabled(in_sketch)
    .contract(&SPLINE_CHANGE_DIFFERENTIABILITY_CONTRACT)
    .output(output_schema_for::<DrawResult>)
    .params(concat!("curves: one or more editable open polynomial fit-point spline ids; differentiability: a value valid for every selected degree (degree 3: 1–2, degree 5: 2–4, degree 7: 3–6, degree 9: 4–8). Returns the curve ids", sketch_target_doc!())),
    CommandSpec::new("sketch.spline.parameter_interval", "Adjust Spline Parameterization", crate::checked!("sketch.spline.parameter_interval", spline_parameter_interval))
        .icon("spline")
        .enabled(in_sketch)
        .contract(&SPLINE_PARAMETER_INTERVAL_CONTRACT)
        .output(output_schema_for::<DrawResult>)
        .params(concat!("curve: open polynomial fit-point spline id; span: zero-based span index; interval: positive parameter interval length; live?: bool for an interactive drag frame. Keeps the parameter values before the span and shifts all following values by the interval change. Later features stay stale until sketch.drag_end during a live drag. Returns the curve id", sketch_target_doc!()))
        .live(spline_parameter_interval_live),
    CommandSpec::new("sketch.spline.join", "Join Splines", crate::checked!("sketch.spline.join", spline_join))
        .icon("sketch_break")
        .enabled(in_sketch)
        .contract(&SPLINE_JOIN_CONTRACT)
        .output(output_schema_for::<DrawResult>)
        .params(concat!("a, b: two open editable spline ids with exact polynomial spans; point: their shared endpoint id. Joins their exact spans into degree-five, seven or nine fit-point splines as needed, averaging every carried derivative at the joint. Adjacent spans share handles where they agree within rounding tolerance. Returns the resulting curve ids", sketch_target_doc!())),
    CommandSpec::new(
        "sketch.spline.control_polygon",
        "Add Control Polygon",
        crate::checked!("sketch.spline.control_polygon", spline_control_polygon),
    )
    .icon("spline_cv")
    .enabled(in_sketch)
    .contract(&SPLINE_CONTROL_POLYGON_CONTRACT)
    .output(output_schema_for::<DrawResult>)
    .params(concat!("curve: an editable control point spline id. Add finite construction segments between its own control points for sketch constraints and dimensions. Returns the segment ids in order", sketch_target_doc!())),
    CommandSpec::new("sketch.spline.handles", "Add Tangent Handles", crate::checked!("sketch.spline.handles", spline_handles))
        .icon("spline")
        .enabled(in_sketch)
        .contract(&SPLINE_HANDLES_CONTRACT)
        .output(output_schema_for::<SplineHandlesResult>)
        .params(concat!("curve: editable fit point spline id: adds a construction guide from each fit point to its tangent handle. The spline's derivative-handle points already exist; this command makes the tangent guides available. Returns curve, handles: tangent point ids in fit point order, derivative_handles: all point ids grouped by fit point and derivative order", sketch_target_doc!())),
    CommandSpec::new("sketch.spline.reset_handles", "Reset Tangent Handles", crate::checked!("sketch.spline.reset_handles", spline_reset_handles))
        .icon("spline")
        .enabled(in_sketch)
        .contract(&SPLINE_RESET_HANDLES_CONTRACT)
        .output(output_schema_for::<SplineResetHandlesResult>)
        .params(concat!("curve: fit point spline id: removes its tangent handles (the handle points, their construction lines and the constraints on them), so the curve runs through its fit points as if the handles had never been moved; selected, it shows them again where they start. Refused for a spline without tangent handles. Returns curve, removed: the removed handle point ids in fit point order", sketch_target_doc!())),
    CommandSpec::new("sketch.spline.reverse", "Reverse Spline Direction", crate::checked!("sketch.spline.reverse", spline_reverse))
        .icon("spline")
        .enabled(in_sketch)
        .contract(&SPLINE_REVERSE_CONTRACT)
        .output(output_schema_for::<SplineReverseResult>)
        .params(concat!("curve: spline id (fit point, control point or closed): its last point becomes its first and the curve runs the other way along the same path; its points and the constraints on them stay. Refused for a projected spline and for one an offset uses or makes. Returns curve", sketch_target_doc!())),
    CommandSpec::new("sketch.conic", "Conic Curve", crate::checked!("sketch.conic", conic))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("conic")
        .enabled(in_sketch)
        .contract(&CONIC_CONTRACT)
        .output(output_schema_for::<DrawResult>)
        .params(concat!("start, end, apex: [x,y] or point refs; rho?: 0…1 (default 0.5: parabola)", sketch_target_doc!(), created_doc!())),
    CommandSpec::new("sketch.blend_curve", "Blend Curve", crate::checked!("sketch.blend_curve", blend))
        .in_sketch_part()
        .at("SKETCH", "MODIFY")
        .icon("blend")
        .enabled(in_sketch)
        .contract(&BLEND_CONTRACT)
        .output(output_schema_for::<DrawResult>)
        .params(concat!(
            "a, b: end points of two curves (\"l1.end\", \"a2.start\"), continuity?: g1|g2|g3|g4 (default g1: a tangent spline; g2…g4 match the reference curves' curvature, curvature rate and 4th derivative as well, as one Bézier of degree 5, 7 or 9); construction?",
            sketch_target_doc!(),
            created_doc!()
        )),
    CommandSpec::new("sketch.centerline", "Centerline", crate::checked!("sketch.centerline", centerline))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("centerline")
        .enabled(in_sketch)
        .contract(&CENTERLINE_CONTRACT)
        .output(output_schema_for::<LineTypeResult>)
        .params(concat!("curves: [line ids], value?: bool (default toggles): centerline line type (not in profiles; an axis)", sketch_target_doc!())),
    CommandSpec::new("sketch.infinite", "Infinite Line", crate::checked!("sketch.infinite", infinite_line))
        .in_sketch_part()
        .icon("infinite")
        .enabled(in_sketch)
        .contract(&INFINITE_CONTRACT)
        .output(output_schema_for::<LineTypeResult>)
        .params(concat!("curves: [line ids], value?: bool (default toggles): infinite line type (#1359): construction geometry drawn across the whole view through the line's two points; off, a normal line", sketch_target_doc!())),
    CommandSpec::new("sketch.text", "Text", crate::checked!("sketch.text", text))
        .at("SKETCH", "CREATE")
        .icon("sketch_text")
        .enabled(in_sketch)
        .contract(&TEXT_CONTRACT)
        .output(output_schema_for::<TextResult>)
        .params(concat!(
        "text: string (\\n breaks lines), or text_expression: the words built from text parameters (parameters.add with unit text), number parameters and quoted texts joined by + (\"Label + '-L'\", \"'W' + Width\"; a number parameter shows its value in the design's units, \"85 mm\", an angle in degrees, \"30°\"; number(Width) is the number alone and number(Width, 2) has 2 decimals): the text keeps it, its words follow the parameters (a parameter edit or a configuration row relabels it) and `exprs` returns it as `text`; at: baseline start [x,y], height?: capital height mm (default 5), angle?: deg; at's x and y, height and angle each take a number or an expression over the design's parameters as a string (\"plate_width / 2\", \"label_size\"): the text keeps the expression, follows the parameters, and returns it in `exprs`; an expression naming no parameter is the number it comes to, a bare number in one is in the design's units, \
         font?: =LabelFont to follow a text parameter naming an installed family (returned as `exprs.font`), an installed font's family or full name, or a .ttf/.otf file path (~ and %VAR% expand; default: the built-in Liberation Sans; returns `warnings` when characters lack glyphs in the font), ",
        text_style_doc!(),
        text_sketch_doc!(),
        created_doc!()
    )),
    CommandSpec::new("sketch.edit_text", "Edit Text", crate::checked!("sketch.edit_text", edit_text))
        .icon("edit")
        .enabled(in_sketch)
        .live(edit_text_live)
        .contract(&EDIT_TEXT_CONTRACT)
        .output(output_schema_for::<EditTextResult>)
        .params(concat!(
            "link: the text's link id (or entity: one of its curves), text? or text_expression? (as in sketch.text; typed words replace the expression), at?, height?, angle?: deg (numbers or expressions as in sketch.text; a number replaces an expression, and so does moving the text), font?: =LabelFont as in sketch.text, family or file path (a literal replaces the parameter, empty: the built-in font; returns `warnings` when characters lack glyphs in the font), ",
            text_style_doc!(),
            " (each kept when left out); or edits: [{link or entity, text?, at?, …}]: several texts changed together, the design rebuilt once \
             (all or nothing; returns edits: each one's result); live?: bool: one frame of an interactive change (the sketch is solved, the features after it stay as they were until `sketch.drag_end`)",
            text_sketch_doc!(),
            created_doc!()
        )),
];

/// A reply made of a typed value, which is also what its output schema describes.
fn reply<T: serde::Serialize>(value: T) -> Result<Value> {
    serde_json::to_value(value).map_err(|e| EngineError::Other(e.to_string()))
}

/// What a drawing command returns: the curves and constraints it made, and the sketch's solve.
fn drawn_result(out: (Vec<String>, Vec<String>), info: Value) -> DrawResult {
    DrawResult { curves: out.0, constraints: out.1, sketch: info, created: None, param_warnings: Vec::new() }
}

fn drawn(out: (Vec<String>, Vec<String>), info: Value) -> Result<Value> {
    reply(drawn_result(out, info))
}

/// The style a command's parameters give, over `old`.
fn text_style(p: &Value, cmd: &str, old: TextStyle) -> Result<TextStyle> {
    let mut style = old;
    for (key, slot) in [("bold", &mut style.bold), ("italic", &mut style.italic), ("reverse", &mut style.reverse)] {
        match p.get(key) {
            None | Some(Value::Null) => {}
            Some(Value::Bool(b)) => *slot = *b,
            Some(_) => return Err(bad(cmd, format!("`{key}` must be true or false"))),
        }
    }
    match p.get("align") {
        None | Some(Value::Null) => {}
        Some(Value::String(a)) => {
            style.align = match a.trim().to_ascii_lowercase().as_str() {
                "left" => TextAlign::Left,
                "center" | "centre" => TextAlign::Center,
                "right" => TextAlign::Right,
                _ => return Err(bad(cmd, "`align` must be left, center or right")),
            }
        }
        Some(_) => return Err(bad(cmd, "`align` must be left, center or right")),
    }
    const VERTICAL_MUST: &str = "`vertical_align` must be baseline, top, middle or bottom";
    match p.get("vertical_align") {
        None | Some(Value::Null) => {}
        Some(Value::String(a)) => {
            style.vertical_align = match a.trim().to_ascii_lowercase().as_str() {
                "baseline" => TextVerticalAlign::Baseline,
                "top" => TextVerticalAlign::Top,
                "middle" | "center" | "centre" => TextVerticalAlign::Middle,
                "bottom" => TextVerticalAlign::Bottom,
                _ => return Err(bad(cmd, VERTICAL_MUST)),
            }
        }
        Some(_) => return Err(bad(cmd, VERTICAL_MUST)),
    }
    // An expression (a string) is `text_source`'s to read.
    if p.get("letter_spacing").is_some_and(|v| !v.is_null() && !v.is_string()) {
        style.letter_spacing = num(p, "letter_spacing")
            .filter(|v| v.is_finite())
            .ok_or_else(|| bad(cmd, "`letter_spacing` must be a length in mm, or an expression"))?;
    }
    if p.get("line_spacing").is_some_and(|v| !v.is_null() && !v.is_string()) {
        let s =
            num(p, "line_spacing").filter(|v| v.is_finite()).ok_or_else(|| bad(cmd, "`line_spacing` must be a positive factor, or an expression"))?;
        if s <= 0.0 {
            return Err(bad(cmd, "`line_spacing` must be a positive factor"));
        }
        style.line_spacing = s;
    }
    match p.get("path") {
        None | Some(Value::Null) => {}
        Some(Value::String(c)) if c.trim().is_empty() => style.path = None,
        Some(Value::String(c)) => style.path = Some(c.trim().to_string()),
        Some(_) => return Err(bad(cmd, "`path` must be a curve id")),
    }
    Ok(style)
}

/// What a text's `at` must be.
#[doc(hidden)]
pub const AT_MUST: &str = "`at` must be the baseline start [x, y], each a number or an expression";

/// One number of a text, from a command's parameter `key`. A number is that number (mm, or
/// degrees for the angle). A string is an expression over the design's parameters: a bare number
/// in it is in the design's units (degrees for the angle), and it is kept as an expression when
/// it names a parameter, so that the text follows it; one that names none is the number it comes
/// to. Returns the value (mm or radians) and the expression kept. Anything else is refused with
/// `must`.
pub(super) fn text_number(doc: &solidcraft_doc::Document, v: &Value, cmd: &str, key: &str, must: &str, angle: bool) -> Result<(f64, Option<String>)> {
    use solidcraft_doc::expr::Kind;
    text_number_in(doc, v, cmd, key, must, if angle { Kind::Angle } else { Kind::Length }, false)
}

/// Shared numeric parsing with explicit paper defaults. The source parameter
/// evaluator still sees the original design and its own parameter units.
pub(super) fn text_number_in(
    doc: &solidcraft_doc::Document,
    v: &Value,
    cmd: &str,
    key: &str,
    must: &str,
    kind: solidcraft_doc::expr::Kind,
    paper: bool,
) -> Result<(f64, Option<String>)> {
    use solidcraft_doc::expr::{self, Kind};
    let angle = kind == Kind::Angle;
    match v {
        Value::Number(n) => {
            let x = n.as_f64().and_then(crate::params::finite).ok_or_else(|| bad(cmd, must))?;
            Ok((if angle { x.to_radians() } else { x }, None))
        }
        Value::String(e) if !e.trim().is_empty() && e.len() <= 4096 => {
            let e = if paper { e.trim().to_string() } else { doc.with_design_unit(e.trim(), kind) };
            match super::sketch::rebuilt_value(doc, &e, kind, paper) {
                Ok(x) => {
                    let x = crate::params::finite(x).ok_or_else(|| bad(cmd, must))?;
                    Ok((x, (!expr::references(&e).is_empty()).then_some(e)))
                }
                // Say what is wrong with it (an unknown parameter, a length where an angle goes).
                Err(error) => Err(bad(cmd, format!("{key}: {error}"))),
            }
        }
        _ => Err(bad(cmd, must)),
    }
}

/// A text field's number and expression: [`text_number_in`], and a value typed as a definition
/// (`gap = 2 mm`, #4071) is kept too, so the design stores that parameter and the text follows it.
fn text_value(
    doc: &solidcraft_doc::Document,
    v: &Value,
    cmd: &str,
    key: &str,
    must: &str,
    kind: solidcraft_doc::expr::Kind,
) -> Result<(f64, Option<String>)> {
    let (x, e) = text_number_in(doc, v, cmd, key, must, kind, false)?;
    let defined = match v {
        Value::String(t) if solidcraft_doc::expr::definition(t.trim()).is_some() => Some(doc.with_design_unit(t.trim(), kind)),
        _ => None,
    };
    Ok((x, e.or(defined)))
}

/// A text's values as `text_source` works on them: text, place, height, angle (radians), font,
/// custom RGB colour, style and the expressions behind the values.
type TextValues = (String, Vec2, f64, f64, Option<String>, Option<[u8; 3]>, TextStyle, TextExprs);

/// A text's source from a command's parameters: what is given replaces what `old` has (the
/// defaults, for a new text); what is left out stays, an expression with its number. A number
/// replaces an expression. An input that is not understood is refused, not ignored.
fn text_source(doc: &solidcraft_doc::Document, design: Option<&str>, p: &Value, cmd: &str, old: Option<TextValues>) -> Result<LinkSource> {
    let (t0, mut at, mut height, mut angle, f0, c0, s0, mut exprs) =
        old.unwrap_or((String::new(), Vec2::ZERO, 5.0, 0.0, None, None, TextStyle::default(), TextExprs::default()));

    let text = match (p.get("text").filter(|v| !v.is_null()), p.get("text_expression").filter(|v| !v.is_null())) {
        (Some(_), Some(_)) => return Err(bad(cmd, "give `text` or `text_expression`, not both")),
        (None, None) => t0,
        (Some(Value::String(t)), None) => {
            exprs.text = None;
            t.clone()
        }
        (None, Some(Value::String(e))) => {
            let words = doc.eval_words(e.trim(), &doc.param_values().0).map_err(|error| bad(cmd, format!("`text_expression`: {error}")))?;
            exprs.text = Some(e.trim().to_string());
            words
        }
        (Some(_), None) => return Err(bad(cmd, "`text` must be a string")),
        (None, Some(_)) => return Err(bad(cmd, "`text_expression` must be a string")),
    };
    let text = solidcraft_sketch::clean_text(&text);
    if text.trim().is_empty() {
        return Err(bad(cmd, "`text` must not be empty"));
    }
    if text.chars().count() > solidcraft_sketch::MAX_TEXT_CHARS {
        return Err(bad(cmd, "text too long"));
    }
    match p.get("at") {
        None | Some(Value::Null) => {}
        Some(Value::Array(a)) => {
            let [x, y] = a.as_slice() else { return Err(bad(cmd, AT_MUST)) };
            (at.x, exprs.x) = text_value(doc, x, cmd, "`at` x", AT_MUST, solidcraft_doc::expr::Kind::Length)?;
            (at.y, exprs.y) = text_value(doc, y, cmd, "`at` y", AT_MUST, solidcraft_doc::expr::Kind::Length)?;
        }
        Some(v) => {
            at = crate::params::vec2(v).ok_or_else(|| bad(cmd, AT_MUST))?;
            (exprs.x, exprs.y) = (None, None);
        }
    }
    if let Some(v) = p.get("height").filter(|v| !v.is_null()) {
        (height, exprs.height) =
            text_value(doc, v, cmd, "`height`", "`height` must be a length in mm, or an expression", solidcraft_doc::expr::Kind::Length)?;
    }
    if !(height > 1e-6 && height < 1e5) {
        return Err(bad(cmd, if height >= 1e5 { "`height` must be less than 100000 mm" } else { "`height` must be positive" }));
    }
    if let Some(v) = p.get("angle").filter(|v| !v.is_null()) {
        (angle, exprs.angle) =
            text_value(doc, v, cmd, "`angle`", "`angle` must be an angle in degrees, or an expression", solidcraft_doc::expr::Kind::Angle)?;
    }
    let font = match p.get("font") {
        None | Some(Value::Null) => f0,
        Some(Value::String(f)) => {
            exprs.font = solidcraft_doc::Document::font_parameter(f).map(str::to_owned);
            // A literal file relative to the design's folder is kept whole (#20502).
            (!f.trim().is_empty() && exprs.font.is_none()).then(|| super::design_link::whole_font(design, f).unwrap_or_else(|| f.trim().to_string()))
        }
        Some(_) => return Err(bad(cmd, "`font` must be a font family name or a font file path")),
    };
    let font = match &exprs.font {
        Some(name) => Some(doc.text_font(name, &doc.param_values().0).map_err(|error| bad(cmd, format!("`font`: {error}")))?),
        None => font,
    };
    let color = match p.get("color") {
        None => c0,
        Some(Value::Null) => None,
        Some(Value::Array(a)) if a.len() == 3 => {
            let mut rgb = [0u8; 3];
            for (i, v) in a.iter().enumerate() {
                let n = v.as_u64().filter(|n| *n <= 255).ok_or_else(|| bad(cmd, "`color` must be three RGB values from 0 to 255"))?;
                rgb[i] = n as u8;
            }
            Some(rgb)
        }
        Some(_) => return Err(bad(cmd, "`color` must be three RGB values from 0 to 255")),
    };
    let mut style = text_style(p, cmd, s0)?;
    // The spacing: a number replaces an expression, a string is one (in the design's units for
    // the letter spacing; the line spacing is a factor).
    match p.get("letter_spacing") {
        None | Some(Value::Null) => {}
        Some(v @ Value::String(_)) => {
            (style.letter_spacing, exprs.letter_spacing) = text_value(
                doc,
                v,
                cmd,
                "`letter_spacing`",
                "`letter_spacing` must be a length in mm, or an expression",
                solidcraft_doc::expr::Kind::Length,
            )?;
        }
        Some(_) => exprs.letter_spacing = None,
    }
    match p.get("line_spacing") {
        None | Some(Value::Null) => {}
        Some(v @ Value::String(_)) => {
            (style.line_spacing, exprs.line_spacing) = text_value(
                doc,
                v,
                cmd,
                "`line_spacing`",
                "`line_spacing` must be a positive factor, or an expression",
                solidcraft_doc::expr::Kind::Unitless,
            )?;
            if style.line_spacing <= 0.0 {
                return Err(bad(cmd, "`line_spacing` must be a positive factor"));
            }
        }
        Some(_) => exprs.line_spacing = None,
    }
    // An unknown font, an unreadable file or a style the font lacks is an error now, not a lost
    // link later; so is a font file outside an agent's folders (the font reader asks `vfs`).
    solidcraft_sketch::font_data_styled(font.as_deref(), style.bold, style.italic).map_err(|e| bad(cmd, e.to_string()))?;
    Ok(LinkSource::Text { text, at, height, angle, font, color, style, exprs: Box::new(exprs) })
}

/// The expressions behind a text's values, for a command's reply (`{"height": "plate_h / 10"}`).
fn text_exprs(src: &LinkSource) -> Option<TextExpressions> {
    let LinkSource::Text { exprs, .. } = src else { return None };
    let out = TextExpressions {
        x: exprs.x.clone(),
        y: exprs.y.clone(),
        height: exprs.height.clone(),
        angle: exprs.angle.clone(),
        letter_spacing: exprs.letter_spacing.clone(),
        line_spacing: exprs.line_spacing.clone(),
        text: exprs.text.clone(),
        font: exprs.font.clone(),
    };
    let any = [&out.x, &out.y, &out.height, &out.angle, &out.letter_spacing, &out.line_spacing, &out.text, &out.font].iter().any(|e| e.is_some());
    any.then_some(out)
}

fn text(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.text";
    if p.get("at").is_none_or(Value::is_null) {
        return Err(bad(cmd, AT_MUST));
    }
    let src = text_source(&s.doc, s.path.as_deref(), p, cmd, None)?;
    let id = sketch_store::active(s).ok_or_else(|| bad(cmd, "no sketch is being edited"))?;
    let exprs = text_exprs(&src);
    let (l, curves, guide, warnings) = sketch_store::update(s, id, |_, _, sk| {
        // While a group is open for editing its contents, a new text's path must not change a
        // curve outside that group.
        if let Some(open) = sk.open_group_now()
            && let LinkSource::Text { style, .. } = &src
            && let Some(path_id) = style.path.as_deref()
            && let Some((_, inside)) = sk.open_contents()
            && let Some(ci) = sk.curve_index(path_id)
            && !inside.get(ci).copied().unwrap_or(false)
        {
            return Err(bad(
                cmd,
                format!("`{path_id}` is outside group {}, which is open for editing its contents: close the group first", open.label()),
            ));
        }
        // A text needs nothing outside its sketch (a path is one of its curves).
        let (geom, missing) = sk.text_source_geometry_with_missing(&src).map_err(|e| bad(cmd, e.to_string()))?;
        if geom.is_empty() {
            return Err(bad(cmd, "the text makes no outline"));
        }
        let font = match &src {
            LinkSource::Text { font, .. } => font.as_deref(),
            _ => None,
        };
        let warnings: Vec<String> = solidcraft_sketch::missing_glyph_warning(font, &missing).into_iter().collect();
        let guide = guide(sk, &src);
        let l = sk.add_link(LinkKind::Text, src, &geom)?;
        let curves = ids_of(sk, &sk.link_curves(&l));
        Ok((l, curves, guide, warnings))
    })?;
    reply(TextResult { change: TextChange { link: l, curves, guide, exprs }, created: None, param_warnings: Vec::new(), warnings })
}

/// A text's path is its guide: the curve it follows becomes construction. Left as it was, it
/// would cut the letters standing on it (and the ones hanging below it) into pieces, each
/// profile a piece of a letter and of the curve, and picking the text would pick those pieces.
/// Taking the text off the curve leaves the curve as it is. The curve made construction, if any.
fn guide(sk: &mut Sketch, src: &LinkSource) -> Option<String> {
    let LinkSource::Text { style, .. } = src else { return None };
    let id = style.path.as_ref()?;
    let curve = sk.curve_index(id).and_then(|c| sk.curves.get_mut(c))?;
    if curve.construction {
        return None;
    }
    curve.construction = true;
    curve.centerline = false;
    Some(id.clone())
}

/// The text source owning an outline or one of its linked points.
pub(super) fn text_link<'a>(sk: &'a Sketch, entity: &str) -> Option<&'a str> {
    let link = sk
        .curve_index(entity)
        .and_then(|i| sk.curves.get(i))
        .and_then(|c| c.link.as_deref())
        .or_else(|| sk.resolve_point(entity).and_then(|i| sk.points.get(i)).and_then(|p| p.link.as_deref()))?;
    sk.link(link).filter(|source| source.kind == LinkKind::Text).map(|source| source.id.as_str())
}

pub(super) enum TextTarget {
    InPlace,
    /// A new text, with its new path ID when its path is also copied, and its new group's frame
    /// (`(origin, angle)`) when copied as part of a whole group.
    Copy {
        path: Option<String>,
        grouped: bool,
        frame: Option<(Vec2, f64)>,
    },
}

/// Transform a text source as a unit; generated outlines remain linked and editable.
pub(super) fn move_text(sk: &mut Sketch, link: &str, translate: Vec2, rotation: f64, center: Vec2) -> Result<Vec<usize>> {
    let (sin, cos) = rotation.det_sin_cos();
    let place = move |q: Vec2| {
        let q = q - center;
        center + Vec2::new(q.x * cos - q.y * sin, q.x * sin + q.y * cos) + translate
    };
    transform_text(sk, "sketch.move", link, &place, rotation, 1.0, TextTarget::InPlace)
}

/// Place a text source as a unit: its baseline start goes where `place` takes it, its angle
/// turns by `rotation` and its height and letter spacing scale by `factor`. Generated outlines
/// remain linked and editable.
pub(super) fn transform_text(
    sk: &mut Sketch,
    cmd: &str,
    link: &str,
    place: &dyn Fn(Vec2) -> Vec2,
    rotation: f64,
    factor: f64,
    target: TextTarget,
) -> Result<Vec<usize>> {
    let Some(LinkSource::Text { text, at, height, angle, font, color, mut style, mut exprs }) = sk.link(link).map(|l| l.source.clone()) else {
        return Err(bad(cmd, "the selected source is not text"));
    };
    let copy = matches!(target, TextTarget::Copy { .. });
    let frame = match target {
        TextTarget::Copy { path: Some(path), grouped, frame } => {
            if grouped && sk.text_path_swaps_ends(&path, rotation) {
                style.reverse = !style.reverse;
            }
            style.path = Some(path);
            frame
        }
        TextTarget::Copy { path: None, frame, .. } => {
            if style.path.is_some() {
                return Err(bad(cmd, "a text on a path follows its curve: move the curve, or take the text off it"));
            }
            frame
        }
        TextTarget::InPlace => {
            if style.path.is_some() {
                return Err(bad(cmd, "a text on a path follows its curve: move the curve, or take the text off it"));
            }
            None
        }
    };
    let moved = place(at);
    // What the move changes is a number now, not the expression it was; the rest stays.
    if (moved.x - at.x).abs() > 1e-12 {
        exprs.x = None;
    }
    if (moved.y - at.y).abs() > 1e-12 {
        exprs.y = None;
    }
    if rotation.abs() > 1e-12 {
        exprs.angle = None;
    }
    if (factor - 1.0).abs() > 1e-12 {
        exprs.height = None;
        // Letter spacing is a length, so it scales with the letters (line spacing is a factor of them).
        if style.letter_spacing != 0.0 {
            style.letter_spacing *= factor;
            exprs.letter_spacing = None;
        }
    }
    let (at, height, angle) = (moved, height * factor, angle + rotation);
    let source = LinkSource::Text { text, at, height, angle, font, color, style, exprs };
    let geom = sk.text_source_geometry_in_frame(&source, frame)?;
    let link = if copy {
        sk.add_link(LinkKind::Text, source, &geom)?
    } else {
        sk.set_link_source(link, source);
        if sk.update_link(link, &geom)? {
            return Err(bad(cmd, "moving text must preserve its outline topology; edit the text source first"));
        }
        link.to_owned()
    };
    Ok(sk.link_curves(&link))
}

/// The most texts one `sketch.edit_text {edits}` changes.
pub(crate) const MAX_TEXT_EDITS: usize = 1000;

fn edit_text(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.edit_text";
    let id = sketch_store::active(s).ok_or_else(|| bad(cmd, "no sketch is being edited"))?;
    let design = s.path.clone();
    let edited = sketch_store::update(s, id, |_, doc, sk| {
        // The numbers its expressions give now (a parameter may have changed since the sketch was
        // last stored); one that cannot be evaluated is left as it was, to be replaced by this edit.
        let _ = doc.apply_text_values(&doc.param_values().0, sk);
        apply_text_edits(sk, doc, design.as_deref(), p)
    })?;
    reply(edited)
}

/// One frame of an interactive resize or rotation: the sketch is solved and shown, the
/// features after it keep their last result until `sketch.drag_end` evaluates the model.
fn edit_text_live(s: &mut Session, p: &Value) -> Result<(Value, Option<crate::LiveEdit>)> {
    let cmd = "sketch.edit_text";
    let id = sketch_store::active(s).ok_or_else(|| bad(cmd, "no sketch is being edited"))?;
    let design = s.path.clone();
    let (out, report) = super::sketch::edit_solved(s, id, false, solidcraft_sketch::Analysis::Full, |sk, doc| {
        Ok((apply_text_edits(sk, doc, design.as_deref(), p)?, super::sketch::Left::Unsolved))
    })?;
    Ok((reply(out)?, report.map(|report| crate::LiveEdit { sketch: id, report })))
}

/// `sketch.edit_text`'s change: one text's (`link` or `entity`), or each of `edits` in turn.
/// One command, so the features after the sketch are rebuilt once for all of them.
fn apply_text_edits(sk: &mut Sketch, doc: &solidcraft_doc::Document, design: Option<&str>, p: &Value) -> Result<EditTextResult> {
    let cmd = "sketch.edit_text";
    match p.get("edits") {
        None | Some(Value::Null) => {
            let (change, warnings) = apply_text_edit(sk, doc, design, p)?;
            Ok(EditTextResult::One(Box::new(TextResult { change, created: None, param_warnings: Vec::new(), warnings })))
        }
        Some(Value::Array(edits)) => {
            if edits.is_empty() || edits.len() > MAX_TEXT_EDITS {
                return Err(bad(cmd, format!("`edits` must hold 1 to {MAX_TEXT_EDITS} edits")));
            }
            let mut changes = Vec::with_capacity(edits.len());
            let mut warnings = Vec::new();
            for e in edits {
                let (change, w) = apply_text_edit(sk, doc, design, e)?;
                warnings.extend(w.into_iter().map(|msg| format!("{}: {msg}", change.link)));
                changes.push(change);
            }
            Ok(EditTextResult::Many(TextEditsResult { edits: changes, created: None, param_warnings: Vec::new(), warnings }))
        }
        Some(_) => Err(bad(cmd, "`edits` must be a list of edits")),
    }
}

/// `sketch.edit_text`'s change to its sketch: the text source's new values and its outlines
/// regenerated from them.
fn apply_text_edit(sk: &mut Sketch, doc: &solidcraft_doc::Document, design: Option<&str>, p: &Value) -> Result<(TextChange, Vec<String>)> {
    let cmd = "sketch.edit_text";
    let l = match (str_(p, "link"), str_(p, "entity")) {
        (Some(l), _) => l.to_string(),
        (None, Some(e)) => sk.curves.iter().find(|c| c.id == e).and_then(|c| c.link.clone()).ok_or_else(|| bad(cmd, format!("`{e}` is not text")))?,
        _ => return Err(bad(cmd, "give `link` or `entity`")),
    };
    let old = match sk.link(&l).map(|x| (x.kind, x.source.clone())) {
        Some((LinkKind::Text, LinkSource::Text { text, at, height, angle, font, color, style, exprs })) => {
            (text, at, height, angle, font, color, style, *exprs)
        }
        _ => return Err(bad(cmd, format!("`{l}` is not text"))),
    };
    let existing = sk.link_curves(&l);
    if let Some(why) = existing.iter().filter_map(|&ci| sk.curves.get(ci)).find_map(|c| sk.group_refusal(&c.id)) {
        return Err(bad(cmd, why));
    }
    if let Some(open) = sk.open_group_now()
        && let Some((_, inside)) = sk.open_contents()
        && let Some(cid) =
            existing.iter().find(|&&ci| !inside.get(ci).copied().unwrap_or(false)).and_then(|&ci| sk.curves.get(ci)).map(|c| c.id.clone())
    {
        return Err(bad(cmd, format!("`{cid}` is outside group {}, which is open for editing its contents: close the group first", open.label())));
    }
    let src = text_source(doc, design, p, cmd, Some(old))?;
    if let Some(open) = sk.open_group_now()
        && let LinkSource::Text { style, .. } = &src
        && let Some(path_id) = style.path.as_deref()
        && let Some((_, inside)) = sk.open_contents()
        && let Some(ci) = sk.curve_index(path_id)
        && !inside.get(ci).copied().unwrap_or(false)
    {
        return Err(bad(
            cmd,
            format!("`{path_id}` is outside group {}, which is open for editing its contents: close the group first", open.label()),
        ));
    }
    let (geom, missing) = sk.text_source_geometry_with_missing_for(&l, &src).map_err(|e| bad(cmd, e.to_string()))?;
    if geom.is_empty() {
        return Err(bad(cmd, "the text makes no outline"));
    }
    let font = match &src {
        LinkSource::Text { font, .. } => font.as_deref(),
        _ => None,
    };
    let warnings: Vec<String> = solidcraft_sketch::missing_glyph_warning(font, &missing).into_iter().collect();
    let guide = guide(sk, &src);
    let exprs = text_exprs(&src);
    sk.update_link(&l, &geom)?;
    sk.set_link_source(&l, src);
    // Saving an open group closes it on load. Reject an edit that would lose the group then.
    if let Some(group) = sk.open_group_now()
        && group.texts.iter().any(|t| t.link == l)
    {
        let mut closed = sk.clone();
        closed.close_group(&group.id)?;
        if !closed.is_closed_group_text_link(&l) {
            return Err(bad(cmd, "the text and its path must both belong to the group"));
        }
        // On load, only listed members are recaptured. Record a path drawn since opening
        // when this edit makes it a dependency of an existing member.
        if let Some(LinkSource::Text { style, .. }) = closed.link(&l).map(|link| &link.source)
            && let Some(path) = &style.path
            && let Some(open) = sk.groups.iter_mut().find(|b| b.is_open())
            && !open.curves.contains(path)
        {
            open.curves.push(path.clone());
        }
    }
    let curves = ids_of(sk, &sk.link_curves(&l));
    Ok((TextChange { link: l, curves, guide, exprs }, warnings))
}

/// The curve ending at point `pi` and the direction leaving it there. Where a normal and a
/// construction curve share the end, the normal one; a construction curve alone counts too
/// (#28151).
fn end_of(sk: &Sketch, pi: usize) -> Option<(usize, Vec2)> {
    let ending = |construction: bool| {
        sk.curves.iter().enumerate().filter(|(_, c)| c.construction == construction).find_map(|(i, _)| leaving_dir(sk, i, pi).map(|d| (i, d)))
    };
    ending(false).or_else(|| ending(true))
}

/// The continuity a blend asks for: the number of derivatives of each reference curve it
/// matches at both joints (g1 is the tangent construction the tool has always made).
pub(super) fn blend_order(p: &Value, cmd: &str) -> Result<usize> {
    match p.get("continuity") {
        None | Some(Value::Null) => Ok(1),
        Some(Value::String(v)) if v.trim().is_empty() => Ok(1),
        given => Ok(crate::params::continuity(cmd, given, "`continuity`", solidcraft_kernel::Construction::BlendCurve)?.order()),
    }
}

/// Negate the odd-order derivatives: how a curve's derivatives change when it is read backwards.
fn flip_odd(d: &mut [Vec2]) {
    for (i, v) in d.iter_mut().enumerate() {
        if i % 2 == 0 {
            *v = -*v;
        }
    }
}

/// Derivatives 1…`order` of curve `ci`'s continuation through its end point `pi`, in the
/// parameterisation the blend needs at that joint: at the blend's start (`leaving`) the curve's
/// continuation runs away from it, at the blend's end the blend runs into the curve instead, which
/// is the same curve read backwards. The derivatives are those of the one exact piece that ends
/// at `pi`, evaluated at that piece's own end, so an arc gives its circular-motion terms (zero
/// curvature rate included) and a conic the quotient rule's terms. Errors when the curve has no
/// exact piece, when a derivative is not finite (a corrupt or degenerate reference), or when it
/// has no tangent at all: no blend can meet the last case.
fn joint_derivatives(sk: &Sketch, ci: usize, pi: usize, order: usize, leaving: bool, what: &str, cmd: &str) -> Result<Vec<Vec2>> {
    let id = sk.curves.get(ci).map(|c| c.id.as_str()).unwrap_or("?");
    let (start, end) = sk.curves.get(ci).and_then(|c| c.kind.ends()).ok_or_else(|| bad(cmd, format!("`{id}` has no end points")))?;
    let at_end = end == pi;
    if !at_end && start != pi {
        return Err(bad(cmd, format!("`{what}` is not an end point of `{id}`")));
    }
    let pieces = sk.exact_pieces(ci);
    let seg = if at_end { pieces.last() } else { pieces.first() }.ok_or_else(|| bad(cmd, format!("`{id}` has no exact geometry")))?;
    let mut d = seg
        .derivatives(if at_end { 1.0 } else { 0.0 }, order)
        .ok_or_else(|| bad(cmd, format!("`{id}` has no finite derivatives up to order {order} at `{what}`")))?;
    // Reading the piece against its own direction, or reading the continuation into the curve
    // rather than out of it, each reverse the parameterisation once and so flip the odd
    // derivatives: the blend's start wants the continuation away from the reference's end (no
    // flip) or backwards out of its start (flip); its end wants the mirror image of that, so a
    // joint needs a flip exactly when its two readings disagree.
    if at_end != leaving {
        flip_odd(&mut d);
    }
    if !d.first().is_some_and(|t| t.len() > 0.0) {
        return Err(bad(cmd, format!("`{id}` has no tangent at `{what}`")));
    }
    Ok(d)
}

fn blend(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.blend_curve";
    let order = blend_order(p, cmd)?;
    let on_sheet = s.sheet_sketching();
    if on_sheet && order > 2 {
        return Err(bad(cmd, "sheet sketches support G1/G2 blends; higher-order splines need their own bounded record contract"));
    }
    let (out, info) = edit_untied(s, p, cmd, |sk, doc| {
        let pa = req_parg_in(sk, doc, p, "a", cmd, on_sheet)?.idx().ok_or_else(|| bad(cmd, "`a` must be the end point of a curve"))?;
        let pb = req_parg_in(sk, doc, p, "b", cmd, on_sheet)?.idx().ok_or_else(|| bad(cmd, "`b` must be the end point of a curve"))?;
        let (ca, ta) = end_of(sk, pa).ok_or_else(|| bad(cmd, "no curve ends at `a`"))?;
        let (cb, tb) = end_of(sk, pb).ok_or_else(|| bad(cmd, "no curve ends at `b`"))?;
        let (qa, qb) = (sk.point(pa).unwrap_or_default(), sk.point(pb).unwrap_or_default());
        let l = qa.dist(qb);
        if l < 1e-9 || ca == cb && pa == pb {
            return Err(bad(cmd, "the ends must differ"));
        }
        let first_new = sk.points.len();
        let (sp, cons) = if order <= 1 {
            let c1 = sk.add_point(qa + ta * (l / 3.0), None)?;
            let c2 = sk.add_point(qb + tb * (l / 3.0), None)?;
            let sp = sk.add_curve(
                CurveKind::Spline { pts: vec![pa, c1, c2, pb], control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() },
                None,
            )?;
            let cons = vec![add_c(sk, ConstraintKind::Tangent { a: ca, b: sp })?, add_c(sk, ConstraintKind::Tangent { a: cb, b: sp })?];
            (sp, cons)
        } else {
            // One Bézier of degree 2·order + 1 whose controls are the Hermite interpolation of the
            // two references' derivatives, so its 1st…order-th derivatives are theirs at both
            // joints. Tangency comes from the construction, so it needs no tangent constraints.
            let da = joint_derivatives(sk, ca, pa, order, true, "a", cmd)?;
            let db = joint_derivatives(sk, cb, pb, order, false, "b", cmd)?;
            let mut pts: Vec<usize> = Vec::with_capacity(2 * order + 2);
            let cps = solidcraft_geom::hermite_bezier(qa, qb, &da, &db)
                .ok_or_else(|| bad(cmd, "the blend curve could not be built from the derivatives of `a` and `b`"))?;
            for (i, q) in cps.iter().enumerate() {
                pts.push(if i == 0 {
                    pa
                } else if i + 1 == cps.len() {
                    pb
                } else {
                    sk.add_point(*q, None)?
                });
            }
            let degree = u8::try_from(cps.len().saturating_sub(1)).map_err(|_| bad(cmd, "the blend curve needs too many control points"))?;
            let sp = sk.add_curve(CurveKind::Spline { pts, control: true, degree, periodic: false, nurbs: None, handles: Vec::new() }, None)?;
            (sp, Vec::new())
        };
        mark_construction(sk, &[sp], p);
        solve_new_only(sk, first_new);
        Ok((ids_of(sk, &[sp]), cons))
    })?;
    drawn(out, info)
}

fn centerline(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.centerline";
    let ids = string_list(cmd, p, "curves")?;
    if ids.is_empty() {
        return Err(bad(cmd, "`curves` must list lines"));
    }
    let want = crate::params::bool_(p, "value");
    let (n, info) = edit(s, p, cmd, false, |sk, _| {
        switch_line_type(sk, &ids, cmd, |cu| {
            cu.centerline = want.unwrap_or(!cu.centerline);
            if cu.centerline {
                cu.construction = false;
                cu.infinite = false;
            }
        })
    })?;
    reply(LineTypeResult { changed: n, sketch: info, created: None, param_warnings: Vec::new() })
}

fn infinite_line(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.infinite";
    let ids = string_list(cmd, p, "curves")?;
    if ids.is_empty() {
        return Err(bad(cmd, "`curves` must list lines"));
    }
    let want = crate::params::bool_(p, "value");
    let (n, info) = edit(s, p, cmd, false, |sk, _| {
        switch_line_type(sk, &ids, cmd, |cu| {
            // Infinite lines are construction geometry (never in a profile); off, a normal line.
            cu.infinite = want.unwrap_or(!cu.infinite);
            cu.construction = cu.infinite;
            cu.centerline = false;
        })
    })?;
    reply(LineTypeResult { changed: n, sketch: info, created: None, param_warnings: Vec::new() })
}

/// Switch each line of `ids` once with `switch` (a line listed twice is switched once), and say
/// how many of them changed: a line already of the type asked for is not counted.
fn switch_line_type(sk: &mut Sketch, ids: &[String], cmd: &str, switch: impl Fn(&mut solidcraft_sketch::Curve)) -> Result<usize> {
    let mut seen = std::collections::HashSet::new();
    let mut changed = 0;
    for id in ids.iter().filter(|id| seen.insert(id.as_str())) {
        let c = sk.curve_index(id).ok_or_else(|| bad(cmd, format!("unknown curve `{id}`")))?;
        if sk.is_control_polygon_segment(c) {
            return Err(bad(cmd, "control polygon segments stay finite construction lines"));
        }
        let cu = sk.curves.get_mut(c).ok_or_else(|| bad(cmd, "curve"))?;
        if !matches!(cu.kind, CurveKind::Line { .. }) {
            return Err(bad(cmd, format!("`{id}` is not a line")));
        }
        let before = (cu.centerline, cu.construction, cu.infinite);
        switch(cu);
        if (cu.centerline, cu.construction, cu.infinite) != before {
            changed += 1;
        }
    }
    Ok(changed)
}

fn ellipse(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.ellipse";
    let on_sheet = s.sheet_sketching();
    // The centre and the major end follow the parameters a coordinate typed as an expression
    // names, and a minor radius typed as one is a dimension driven by them, as for a circle.
    // A coordinate may read another point's coordinate: it is worked out against the sketch.
    let sk = sketch_store::read_for_command(s, p, cmd)?;
    let ((c, ec), (m, em)) =
        (corner_arg(&s.doc, &sk, p, "center", cmd, s.sheet_sketching())?, corner_arg(&s.doc, &sk, p, "major", cmd, s.sheet_sketching())?);
    let u = (m - c).normalized().ok_or_else(|| bad(cmd, "the major axis end must differ from the centre"))?;
    let a = c.dist(m);
    let typed = if p.get("minor_radius").is_some_and(Value::is_string) { Some(length_expr(s, p, "minor_radius", cmd)?) } else { None };
    let size = typed.as_ref().and_then(|(_, e)| e.clone());
    // The point `q` as its distance from the major axis and `k`, how far inside the major axis
    // span it is (1 at the centre, 0 at a major end).
    let locate = |q: Vec2| -> (f64, f64) {
        let d = q - c;
        let (x, y) = (d.dot(u), d.cross(u).abs());
        (y, 1.0 - (x / a).det_powi(2))
    };
    // The minor radius so the ellipse passes through the point `q`.
    let through = |q: Vec2| -> Result<f64> {
        let (y, k) = locate(q);
        if k <= 1e-12 {
            return Err(bad(cmd, "the minor point must lie within the major axis span"));
        }
        Ok(y / k.sqrt())
    };
    let minor_point = p.get("minor").and_then(crate::params::vec2);
    let r = match (typed.map(|(r, _)| r).or_else(|| num(p, "minor_radius")), minor_point) {
        // Both given: the radius is used, so a point the ellipse does not pass through would be
        // dropped without a word. Refused when they differ.
        (Some(r), Some(q)) if (-1e-12..=1e-12).contains(&locate(q).1) => {
            // A point at a major end sits on the ellipse whatever its minor radius, so it cannot
            // imply one (and the span guard would refuse it): it agrees when it is as far from
            // the axis as an ellipse of the given radius is there (0 at the end itself).
            let (y, k) = locate(q);
            let on = r * k.max(0.0).sqrt();
            if (y - on).abs() > 1e-4 * r.max(1e-9) {
                return Err(bad(
                    cmd,
                    format!(
                        "`minor_radius` {r} mm and the `minor` point disagree: the point is {y} mm from the major axis, at its end, where an ellipse of minor radius {r} mm is {on} mm from it: give `minor` or `minor_radius`, not two that differ"
                    ),
                ));
            }
            r
        }
        (Some(r), Some(q)) => {
            let implied = through(q)?;
            // They agree within 1e-4 of the size (the sketch's own point tolerance scaled by it),
            // so a `minor` point given to four or five figures still draws.
            if (implied - r).abs() > 1e-4 * implied.max(r).max(1e-9) {
                return Err(bad(
                    cmd,
                    format!(
                        "`minor_radius` {r} mm and the `minor` point, which lies on an ellipse of minor radius {implied} mm, disagree: give `minor` or `minor_radius`, not two that differ"
                    ),
                ));
            }
            r
        }
        (Some(r), None) => r,
        (None, Some(q)) => through(q)?,
        // A number the shared reader took for no number at all (1e9 or more) is out of range, not missing.
        _ => match p.get("minor_radius").and_then(Value::as_f64) {
            Some(r) => return Err(bad(cmd, crate::schema::sketch_create::minor_radius_problem(r))),
            None => return Err(bad(cmd, "needs `minor` [x,y] or `minor_radius`")),
        },
    };
    if !(r > 1e-9 && r < 1e8) {
        return Err(bad(cmd, crate::schema::sketch_create::minor_radius_problem(r)));
    }
    let axes = match p.get("axes") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`axes` must be true or false")),
    };
    let (out, info) = edit(s, p, cmd, false, |sk, doc| {
        let ci = sk.add_point(c, None)?;
        let mi = sk.add_point(m, None)?;
        place_point(sk, Some(&ci), ec);
        place_point(sk, Some(&mi), em);
        let e = sk.add_curve(CurveKind::Ellipse { c: ci, m: mi, r }, None)?;
        mark_construction(sk, &[e], p);
        let mut cons = Vec::new();
        if let Some(expr) = &size {
            let pname = if on_sheet {
                expr.clone()
            } else {
                let unit = solidcraft_doc::expr::length_unit_or_mm(&doc.units).to_string();
                doc.new_model_param(expr, &unit)?
            };
            cons.push(sk.add_constraint(ConstraintKind::Radius { c: e, value: r }, Some(pname))?);
        }
        if !axes {
            return Ok((ids_of(sk, &[e]), cons));
        }
        // Its major and minor axes, construction lines through the centre that bisects both:
        // the major one ends at the major end, the minor one is perpendicular to it and ends
        // on the ellipse. Six new coordinates, six equations: the ellipse keeps its 5 degrees
        // of freedom, and each half-axis is a plain distance from the centre to an end.
        let n = u.perp() * r;
        let (m2, n1, n2) = (sk.add_point(c * 2.0 - m, None)?, sk.add_point(c + n, None)?, sk.add_point(c - n, None)?);
        let (major, minor) = (sk.add_line_pts(m2, mi, None)?, sk.add_line_pts(n2, n1, None)?);
        for l in [major, minor] {
            if let Some(cu) = sk.curves.get_mut(l) {
                cu.construction = true;
            }
        }
        cons.extend([
            add_c(sk, ConstraintKind::Midpoint { p: ci, l: major })?,
            add_c(sk, ConstraintKind::Midpoint { p: ci, l: minor })?,
            add_c(sk, ConstraintKind::Perpendicular { a: minor, b: major })?,
            add_c(sk, ConstraintKind::PointOnCurve { p: n1, c: e })?,
        ]);
        Ok((ids_of(sk, &[e]), cons))
    })?;
    drawn(out, info)
}

fn point_list(sk: &mut Sketch, doc: &solidcraft_doc::Document, p: &Value, cmd: &str, paper: bool) -> Result<Vec<usize>> {
    let list = p.get("points").and_then(Value::as_array).ok_or_else(|| bad(cmd, "`points` must be a list"))?;
    if list.len() < 2 || list.len() > solidcraft_sketch::MAX_SPLINE_POINTS {
        return Err(bad(cmd, "a spline needs 2 to 500 points"));
    }
    let mut out = Vec::new();
    for v in list {
        let a = super::sketch::parg_in(sk, doc, v, cmd, paper)?;
        let i = match a.idx() {
            Some(i) => i,
            None => sk.add_point(a.pos(), None)?,
        };
        if out.last() == Some(&i) || out.last().and_then(|l| sk.point(*l)).is_some_and(|q| q.dist(a.pos()) < 1e-9) {
            return Err(bad(cmd, "consecutive points must differ"));
        }
        out.push(i);
    }
    Ok(out)
}

fn spline(s: &mut Session, p: &Value, cmd: &str, control: bool, degree: u8, nurbs: Option<solidcraft_sketch::Nurbs>) -> Result<Value> {
    let on_sheet = s.sheet_sketching();
    let periodic = match p.get("periodic") {
        None => false,
        Some(Value::Bool(v)) => *v,
        _ => return Err(bad(cmd, "periodic must be boolean")),
    };
    if periodic && !control && degree != 3 {
        return Err(bad(cmd, "periodic mode requires a cubic fit spline"));
    }
    let p = &super::sketch_project::snap_points(s, p, cmd)?;
    let (out, info) = edit_untied(s, p, cmd, |sk, doc| {
        let mut pts = point_list(sk, doc, p, cmd, on_sheet)?;
        if periodic
            && !control
            && sk.point(*pts.first().ok_or_else(|| bad(cmd, "missing first point"))?)
                != sk.point(*pts.last().ok_or_else(|| bad(cmd, "missing last point"))?)
        {
            pts.push(*pts.first().ok_or_else(|| bad(cmd, "missing first point"))?);
        }
        // A spline given its own knots refuses them as bad parameters, naming what does not fit.
        let points = pts.len();
        let c = sk.add_curve(CurveKind::Spline { pts, control, degree, periodic, nurbs: nurbs.clone(), handles: Vec::new() }, None).map_err(|e| {
            match &nurbs {
                // Only a refusal of the values themselves is put in the knots' words; a full sketch
                // or a taken id is not about them.
                Some(nurbs) if matches!(e, solidcraft_sketch::SketchError::Invalid(_)) => knots_refused(cmd, &e.to_string(), degree, points, nurbs),
                _ => EngineError::from(e),
            }
        })?;
        mark_construction(sk, &[c], p);
        if control && p.get("control_polygon").and_then(Value::as_bool) == Some(true) {
            sk.add_spline_control_polygon(c)?;
        }
        Ok((ids_of(sk, &[c]), Vec::new()))
    })?;
    drawn(out, info)
}

fn spline_fit(s: &mut Session, p: &Value) -> Result<Value> {
    spline(s, p, "sketch.spline.fit_point", false, 3, None)
}

fn spline_fit5(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.spline.fit_point_5";
    let differentiability = match p.get("differentiability") {
        None | Some(Value::Null) => 2,
        Some(Value::Number(value)) => value
            .as_u64()
            .and_then(|value| u8::try_from(value).ok())
            .ok_or_else(|| bad(cmd, "differentiability must be a whole number from 2 to 4"))?,
        _ => return Err(bad(cmd, "differentiability must be a whole number from 2 to 4")),
    };
    if !(2..=4).contains(&differentiability) {
        return Err(bad(cmd, "differentiability must be from 2 to 4 for degree five"));
    }
    let on_sheet = s.sheet_sketching();
    let derivative_tips = match p.get("derivative_handles") {
        None | Some(Value::Null) => None,
        Some(Value::Array(rows)) if rows.len() <= 500 => rows
            .iter()
            .map(|row| {
                let values = row.as_array().ok_or_else(|| bad(cmd, "each derivative handle row must be a list of [x,y] tips"))?;
                if values.len() > 2 {
                    return Err(bad(cmd, "a degree-five spline row has at most two derivatives"));
                }
                values
                    .iter()
                    .map(|value| crate::params::vec2(value).ok_or_else(|| bad(cmd, "each derivative handle must be [x,y]")))
                    .collect::<Result<Vec<_>>>()
            })
            .collect::<Result<Vec<_>>>()?
            .into(),
        _ => return Err(bad(cmd, "derivative_handles must be a list of at most 500 rows")),
    };
    let p = &super::sketch_project::snap_points(s, p, cmd)?;
    let (out, info) = edit(s, p, cmd, false, |sk, doc| {
        let pts = point_list(sk, doc, p, cmd, on_sheet)?;
        if let Some(derivative_tips) = &derivative_tips {
            if derivative_tips.len() != pts.len() {
                return Err(bad(cmd, "derivative_handles must have one row per fit point"));
            }
            let visible_interior = usize::from(4u8.saturating_sub(differentiability));
            for (index, row) in derivative_tips.iter().enumerate() {
                let expected = if index == 0 || index + 1 == pts.len() { 2 } else { visible_interior };
                if row.len() != expected {
                    return Err(bad(cmd, format!("derivative_handles row {} must contain {expected} visible derivative tips", index + 1)));
                }
                if row
                    .iter()
                    .any(|tip| !tip.is_finite() || tip.x.abs() >= solidcraft_sketch::MAX_COORD || tip.y.abs() >= solidcraft_sketch::MAX_COORD)
                {
                    return Err(bad(cmd, format!("derivative_handles row {} contains a point out of range", index + 1)));
                }
            }
        }
        let c =
            sk.add_curve(CurveKind::Spline { pts: pts.clone(), control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None)?;
        sk.convert_cubic_fit_point_spline_to_polynomial(c).map_err(|error| bad(cmd, error.to_string()))?;
        sk.change_fit_point_spline_degree(&[c], 5).map_err(|error| bad(cmd, error.to_string()))?;
        if differentiability > 2 {
            sk.change_fit_point_spline_differentiability(&[c], differentiability).map_err(|error| bad(cmd, error.to_string()))?;
        }
        if let Some(derivative_tips) = &derivative_tips {
            let handles = match sk.curves.get(c).map(|curve| &curve.kind) {
                Some(CurveKind::Spline { handles, .. }) => handles.clone(),
                _ => return Err(bad(cmd, "degree-five derivative handles are unavailable")),
            };
            for (handle_row, tips) in handles.iter().zip(derivative_tips) {
                for (handle, tip) in handle_row.iter().zip(tips) {
                    let Some(point) = sk.points.get_mut(*handle) else {
                        return Err(bad(cmd, "a derivative handle point is missing"));
                    };
                    point.pos = *tip;
                }
            }
        }
        sk.refresh_spline_derivative_cache().map_err(|e| bad(cmd, e.to_string()))?;
        mark_construction(sk, &[c], p);
        Ok((ids_of(sk, &[c]), Vec::new()))
    })?;
    drawn(out, info)
}

/// `sketch.spline.fit_tolerance`: one spline through as few of a contour's points as keep every
/// given point within the tolerance (#20048). The fit itself is `fit_within_tolerance`; the
/// curve is created as `sketch.spline.fit_point` creates one, through the points it chose.
fn spline_fit_tolerance(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.spline.fit_tolerance";
    let periodic = match p.get("periodic") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(v)) => *v,
        _ => return Err(bad(cmd, "`periodic` must be true or false")),
    };
    let tolerance = match p.get("tolerance") {
        None | Some(Value::Null) => 0.01,
        Some(v) => v
            .as_f64()
            .filter(|t| t.is_finite() && (1e-4..=10.0).contains(t))
            .ok_or_else(|| bad(cmd, "`tolerance` must be a number of mm from 0.0001 to 10"))?,
    };
    let given = vec2_list(cmd, p, "points", 10_000)?;
    if given.len() < 2 {
        return Err(bad(cmd, "a contour needs 2 to 10000 points"));
    }
    let fit = solidcraft_sketch::fit_within_tolerance(&given, tolerance, periodic)?;
    let ((curves, _), info) = edit(s, p, cmd, false, |sk, _| {
        let mut pts = Vec::with_capacity(fit.chosen.len() + usize::from(periodic));
        for q in &fit.chosen {
            let i = sk.add_point(*q, None)?;
            if pts.last().and_then(|l| sk.point(*l)).is_some_and(|r| r.dist(*q) < 1e-9) {
                return Err(bad(cmd, "consecutive points must differ"));
            }
            pts.push(i);
        }
        if periodic
            && sk.point(*pts.first().ok_or_else(|| bad(cmd, "missing first point"))?)
                != sk.point(*pts.last().ok_or_else(|| bad(cmd, "missing last point"))?)
        {
            pts.push(*pts.first().ok_or_else(|| bad(cmd, "missing first point"))?);
        }
        let c = sk.add_curve(CurveKind::Spline { pts, control: false, degree: 3, periodic, nurbs: None, handles: Vec::new() }, None)?;
        mark_construction(sk, &[c], p);
        Ok((ids_of(sk, &[c]), Vec::<String>::new()))
    })?;
    reply(ToleranceSplineResult {
        curve: curves.first().cloned().unwrap_or_default(),
        curves,
        points: fit.chosen.len(),
        closed: periodic,
        deviation: fit.deviation,
        sketch: info,
        created: None,
        param_warnings: Vec::new(),
    })
}
/// `sketch.spline.control_point`: a control point spline of the degree it is given, a cubic
/// without one (#12323).
fn spline_cv3(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.spline.control_point";
    let degree = match p.get("degree") {
        None => 3,
        Some(d) => d
            .as_u64()
            .and_then(|d| u8::try_from(d).ok())
            .filter(|d| (1..=cad_values::MAX_BEZIER_DEGREE as u8).contains(d))
            .ok_or_else(|| bad(cmd, "`degree` must be a whole number from 1 to 9"))?,
    };
    spline(s, p, cmd, true, degree, None)
}
fn spline_cv5(s: &mut Session, p: &Value) -> Result<Value> {
    spline(s, p, "sketch.spline.control_point_5", true, 5, None)
}

/// A list of numbers under `key`, each finite (a JSON number is) and within what a design file
/// holds ([`solidcraft_doc::format::MAX_REAL`] either way): a larger one is taken and the saved
/// design then does not open again.
fn number_list(p: &Value, key: &str, cmd: &str) -> Result<Vec<f64>> {
    p.get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| bad(cmd, format!("`{key}` must be a list of numbers")))?
        .iter()
        .enumerate()
        .map(|(i, x)| {
            let x = x.as_f64().ok_or_else(|| bad(cmd, format!("`{key}` must be a list of numbers")))?;
            if x.abs() > solidcraft_doc::format::MAX_REAL {
                return Err(bad(
                    cmd,
                    format!(
                        "`{key}[{i}]` is {x:e}, past what a design file holds ({:e} either way); a design with it would not open again",
                        solidcraft_doc::format::MAX_REAL
                    ),
                ));
            }
            Ok(x)
        })
        .collect()
}

/// A refusal of the knots or weights of a spline given its own, in the command's words: the
/// parameter, what it holds, and what the points and degree need. The check that refuses them is
/// solidcore's, and its text (an operation's name, then a reason) is not shown as it is; a reason
/// that is not one of the known ones is shown after the parameters it is about.
fn knots_refused(cmd: &str, refusal: &str, degree: u8, points: usize, nurbs: &solidcraft_sketch::Nurbs) -> EngineError {
    let (d, n) = (usize::from(degree), points);
    let (knots, weights) = (&nurbs.knots, &nurbs.weights);
    let known = |reason: &str| refusal.contains(reason);
    let msg = if known("more controls than its degree") {
        format!(
            "`points` must hold more than `degree` ({d}) points and at most {} for a spline with its own knots; {n} were given",
            solidcraft_sketch::MAX_SPLINE_POINTS
        )
    } else if known("invalid clamped knot count or order") {
        let wanted = n.saturating_add(d).saturating_add(1);
        match knots.windows(2).find_map(|w| match w {
            [a, b] if b < a => Some((*a, *b)),
            _ => None,
        }) {
            _ if knots.len() != wanted => {
                format!("`knots` has {} values, but {n} points at degree {d} need {wanted} (points + degree + 1)", knots.len())
            }
            Some((a, b)) => format!("`knots` must not decrease, but {b} follows {a}"),
            None => format!("`knots` ({} values) do not fit {n} points at degree {d}", knots.len()),
        }
    } else if known("must clamp a finite nonempty domain") {
        let k = d + 1;
        let start: Vec<f64> = knots.iter().copied().take(k).collect();
        let end: Vec<f64> = knots.iter().rev().copied().take(k).rev().collect();
        format!(
            "`knots` must start with {k} equal values and end with {k} equal values, the last larger than the first; it starts {start:?} and ends {end:?}"
        )
    } else if known("an interior knot repeats too often") {
        format!("`knots` has an inner value that repeats more than `degree` ({d}) times, or equals the first or last value")
    } else if known("one finite positive weight is needed per control") {
        match weights.iter().position(|w| !(w.is_finite() && *w > 0.0)) {
            Some(i) if weights.len() == n => {
                format!("`weights` must all be above zero, but `weights[{i}]` is {}", weights.get(i).copied().unwrap_or(0.0))
            }
            _ => format!("`weights` has {} values, but one for each of the {n} points is needed", weights.len()),
        }
    } else if known("the control weights differ too much") {
        let (min, max) = weights.iter().fold((f64::INFINITY, 0.0_f64), |(a, b), w| (a.min(*w), b.max(*w)));
        format!("`weights` differ too much: the largest ({max}) is more than 1e12 times the smallest ({min})")
    } else {
        let reason = refusal.rsplit(": ").next().unwrap_or(refusal);
        format!("`knots` ({} values) and `weights` ({} values) do not fit {n} points at degree {d}: {reason}", knots.len(), weights.len())
    };
    bad(cmd, msg)
}

/// `sketch.spline.control_knots`: a control spline of the degree, knots and weights it is given.
/// A weighted spline is exact only at degree 2, where each span is a conic: a higher degree with
/// unequal weights has no exact profile, so it is refused rather than drawn as a polyline.
fn spline_knots(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.spline.control_knots";
    let degree = p
        .get("degree")
        .and_then(Value::as_u64)
        .and_then(|d| u8::try_from(d).ok())
        .filter(|d| (1..=cad_values::MAX_BEZIER_DEGREE as u8).contains(d))
        .ok_or_else(|| bad(cmd, "`degree` must be a whole number from 1 to 9"))?;
    let knots = number_list(p, "knots", cmd)?;
    let weights = match p.get("weights") {
        None | Some(Value::Null) => Vec::new(),
        Some(_) => number_list(p, "weights", cmd)?,
    };
    if weights.windows(2).any(|w| w[0] != w[1]) && degree != 2 {
        return Err(bad(
            cmd,
            "a weighted spline has an exact profile only at degree 2 (a rational quadratic); give equal weights or none at this degree",
        ));
    }
    spline(s, p, cmd, true, degree, Some(solidcraft_sketch::Nurbs { knots, weights }))
}

fn spline_insert_point(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.spline.insert_point";
    let at = req_vec2(cmd, p, "at")?;
    let end = match p.get("end") {
        None | Some(Value::Null) => None,
        Some(Value::String(e)) if e == "start" => Some(true),
        Some(Value::String(e)) if e == "end" => Some(false),
        Some(_) => return Err(bad(cmd, "`end` must be start or end")),
    };
    let ((point, curve), info) = edit(s, p, cmd, false, |sk, _| {
        let id = str_(p, "curve").ok_or_else(|| bad(cmd, "`curve` must be a spline id"))?;
        let c = sk.curve_index(id).ok_or_else(|| bad(cmd, format!("unknown curve `{id}`")))?;
        super::sketch_group::refuse_members(sk, &[id.to_string()], cmd)?;
        let new = match end {
            None => sk.insert_spline_point(c, at),
            Some(at_start) => sk.extend_spline(c, at, at_start),
        }
        .map_err(|e| bad(cmd, e.to_string()))?;
        let point = sk.points.get(new).map(|q| q.id.clone()).ok_or_else(|| bad(cmd, "the new point is missing"))?;
        Ok((point, id.to_string()))
    })?;
    let reply = SplineInsertPointResult { point, curve, sketch: info, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// One point taken out of a spline (#10783).
fn spline_remove_point(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.spline.remove_point";
    let id = str_(p, "curve").ok_or_else(|| bad(cmd, "`curve` must be a spline id"))?.to_string();
    let point = str_(p, "point").ok_or_else(|| bad(cmd, "`point` must be one of the spline's points"))?.to_string();
    let ((point, deleted), info) = edit(s, p, cmd, false, |sk, _| {
        let c = sk.curve_index(&id).ok_or_else(|| bad(cmd, format!("unknown curve `{id}`")))?;
        super::sketch_group::refuse_members(sk, std::slice::from_ref(&id), cmd)?;
        let at = sk.resolve_point(&point).ok_or_else(|| bad(cmd, format!("unknown sketch point `{point}`")))?;
        let name = sk.points.get(at).map_or(point.clone(), |q| q.id.clone());
        let deleted = sk.remove_spline_point(c, at).map_err(|e| bad(cmd, e.to_string()))?;
        Ok((name, deleted))
    })?;
    let reply = SplineRemovePointResult { curve: id, point, deleted, sketch: info, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

fn spline_split(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.spline.split";
    let id = str_(p, "curve").ok_or_else(|| bad(cmd, "`curve` must be a spline id"))?.to_string();
    let point = str_(p, "point").ok_or_else(|| bad(cmd, "`point` must be an interior fit point id"))?.to_string();
    let (curves, info) = edit(s, p, cmd, false, |sk, _| {
        let curve = sk.curve_index(&id).ok_or_else(|| bad(cmd, format!("unknown curve `{id}`")))?;
        let fit = sk.resolve_point(&point).ok_or_else(|| bad(cmd, format!("unknown sketch point `{point}`")))?;
        sk.split_fit_point_spline(curve, fit).map_err(|e| bad(cmd, e.to_string()))
    })?;
    serde_json::to_value(SplineSplitResult { curves: [curves.0, curves.1], point, sketch: info, param_warnings: Vec::new() })
        .map_err(|e| EngineError::Other(e.to_string()))
}

fn spline_convert_to_fit_point(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.spline.convert_to_fit_point";
    let id = str_(p, "curve").ok_or_else(|| bad(cmd, "`curve` must be a spline id"))?.to_string();
    let (out, info) = edit(s, p, cmd, false, |sk, _| {
        let curve = sk.curve_index(&id).ok_or_else(|| bad(cmd, format!("unknown curve `{id}`")))?;
        let curves = sk.convert_spline_to_fit_point(curve).map_err(|e| bad(cmd, e.to_string()))?;
        Ok((curves, Vec::new()))
    })?;
    drawn(out, info)
}

fn spline_convert_to_polynomial(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.spline.convert_to_polynomial";
    let id = str_(p, "curve").ok_or_else(|| bad(cmd, "`curve` must be a spline id"))?.to_string();
    let (out, info) = edit(s, p, cmd, false, |sk, _| {
        let curve = sk.curve_index(&id).ok_or_else(|| bad(cmd, format!("unknown curve `{id}`")))?;
        sk.convert_cubic_fit_point_spline_to_polynomial(curve).map_err(|error| bad(cmd, error.to_string()))?;
        Ok((vec![id.clone()], Vec::new()))
    })?;
    drawn(out, info)
}

fn spline_change_degree(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.spline.change_degree";
    let ids = string_list(cmd, p, "curves")?;
    let degree = p
        .get("degree")
        .and_then(Value::as_u64)
        .and_then(|degree| u8::try_from(degree).ok())
        .ok_or_else(|| bad(cmd, "`degree` must be a fit-point spline degree of 3, 5, 7 or 9"))?;
    let (out, info) = edit(s, p, cmd, false, |sk, _| {
        let indices = ids.iter().map(|id| sk.curve_index(id).ok_or_else(|| bad(cmd, format!("unknown curve `{id}`")))).collect::<Result<Vec<_>>>()?;
        sk.change_fit_point_spline_degree(&indices, degree).map_err(|error| bad(cmd, error.to_string()))?;
        Ok((ids.clone(), Vec::new()))
    })?;
    drawn(out, info)
}

fn spline_change_differentiability(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.spline.change_differentiability";
    let ids = string_list(cmd, p, "curves")?;
    let differentiability = p
        .get("differentiability")
        .and_then(Value::as_u64)
        .and_then(|value| u8::try_from(value).ok())
        .filter(|value| (1..=8).contains(value))
        .ok_or_else(|| bad(cmd, "`differentiability` must be a whole number from 1 to 8"))?;
    let (out, info) = edit(s, p, cmd, false, |sk, _| {
        let indices = ids.iter().map(|id| sk.curve_index(id).ok_or_else(|| bad(cmd, format!("unknown curve `{id}`")))).collect::<Result<Vec<_>>>()?;
        sk.change_fit_point_spline_differentiability(&indices, differentiability).map_err(|error| bad(cmd, error.to_string()))?;
        Ok((ids.clone(), Vec::new()))
    })?;
    drawn(out, info)
}

fn spline_parameter_interval(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.spline.parameter_interval";
    let id = str_(p, "curve").ok_or_else(|| bad(cmd, "`curve` must be a spline id"))?.to_string();
    let span = p
        .get("span")
        .and_then(Value::as_u64)
        .and_then(|value| usize::try_from(value).ok())
        .ok_or_else(|| bad(cmd, "`span` must be a nonnegative span index"))?;
    let interval = p.get("interval").and_then(Value::as_f64).ok_or_else(|| bad(cmd, "`interval` must be a positive number"))?;
    let (out, info) = edit(s, p, cmd, false, |sk, _| {
        let curve = sk.curve_index(&id).ok_or_else(|| bad(cmd, format!("unknown curve `{id}`")))?;
        sk.set_fit_point_span_parameter_interval(curve, span, interval).map_err(|error| bad(cmd, error.to_string()))?;
        Ok((vec![id.clone()], Vec::new()))
    })?;
    drawn(out, info)
}

/// One frame of Alt-dragging a spline interval, kept in the gesture's original undo step.
fn spline_parameter_interval_live(s: &mut Session, p: &Value) -> Result<(Value, Option<crate::LiveEdit>)> {
    let cmd = "sketch.spline.parameter_interval";
    let id = str_(p, "curve").ok_or_else(|| bad(cmd, "`curve` must be a spline id"))?.to_string();
    let span = p
        .get("span")
        .and_then(Value::as_u64)
        .and_then(|value| usize::try_from(value).ok())
        .ok_or_else(|| bad(cmd, "`span` must be a nonnegative span index"))?;
    let interval = p.get("interval").and_then(Value::as_f64).ok_or_else(|| bad(cmd, "`interval` must be a positive number"))?;
    let sketch = sketch_store::active(s).ok_or_else(|| bad(cmd, "no sketch is being edited"))?;
    let (out, report) = super::sketch::edit_solved(s, sketch, false, solidcraft_sketch::Analysis::Full, |sk, _| {
        let curve = sk.curve_index(&id).ok_or_else(|| bad(cmd, format!("unknown curve `{id}`")))?;
        sk.set_fit_point_span_parameter_interval(curve, span, interval).map_err(|error| bad(cmd, error.to_string()))?;
        Ok(((vec![id.clone()], Vec::new()), super::sketch::Left::Unsolved))
    })?;
    let reply = drawn(out, report.as_ref().map_or(Value::Null, super::sketch::report_json))?;
    Ok((reply, report.map(|report| crate::LiveEdit { sketch, report })))
}

fn spline_join(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.spline.join";
    let a = str_(p, "a").ok_or_else(|| bad(cmd, "`a` must be a spline id"))?.to_string();
    let b = str_(p, "b").ok_or_else(|| bad(cmd, "`b` must be a spline id"))?.to_string();
    let point = str_(p, "point").ok_or_else(|| bad(cmd, "`point` must be their shared endpoint id"))?.to_string();
    let (out, info) = edit(s, p, cmd, false, |sk, _| {
        let first = sk.curve_index(&a).ok_or_else(|| bad(cmd, format!("unknown curve `{a}`")))?;
        let second = sk.curve_index(&b).ok_or_else(|| bad(cmd, format!("unknown curve `{b}`")))?;
        let joint = sk.resolve_point(&point).ok_or_else(|| bad(cmd, format!("unknown sketch point `{point}`")))?;
        let curves = sk.join_fit_point_splines(first, second, joint).map_err(|e| bad(cmd, e.to_string()))?;
        Ok((curves, Vec::new()))
    })?;
    drawn(out, info)
}

fn spline_control_polygon(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.spline.control_polygon";
    let id = str_(p, "curve").ok_or_else(|| bad(cmd, "`curve` must be a spline id"))?;
    let (out, info) = edit(s, p, cmd, false, |sk, _| {
        let curve = sk.curve_index(id).ok_or_else(|| bad(cmd, format!("unknown curve `{id}`")))?;
        super::sketch_group::refuse_members(sk, &[id.to_string()], cmd)?;
        let sides = sk.add_spline_control_polygon(curve).map_err(|error| bad(cmd, error.to_string()))?;
        Ok((ids_of(sk, &sides), Vec::new()))
    })?;
    drawn(out, info)
}

fn spline_handles(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.spline.handles";
    let id = str_(p, "curve").ok_or_else(|| bad(cmd, "`curve` must be a spline id"))?.to_string();
    let ((handles, derivative_handles), info) = edit(s, p, cmd, false, |sk, _| {
        let c = sk.curve_index(&id).ok_or_else(|| bad(cmd, format!("unknown curve `{id}`")))?;
        super::sketch_group::refuse_members(sk, std::slice::from_ref(&id), cmd)?;
        if sk.curves.iter().any(|curve| curve.spline_handle_of.as_deref() == Some(id.as_str())) {
            return Err(bad(cmd, format!("`{id}` already has tangent handles")));
        }
        sk.add_spline_handles(c).map_err(|e| bad(cmd, e.to_string()))?;
        let rows = match sk.curves.get(c).map(|curve| &curve.kind) {
            Some(CurveKind::Spline { handles, .. }) => handles,
            _ => return Err(bad(cmd, format!("`{id}` is not a fit-point spline"))),
        };
        let derivative_handles: Vec<Vec<String>> =
            rows.iter().map(|row| row.iter().filter_map(|handle| sk.points.get(*handle).map(|point| point.id.clone())).collect()).collect();
        let tangent_handles = derivative_handles.iter().filter_map(|row| row.first().cloned()).collect();
        Ok((tangent_handles, derivative_handles))
    })?;
    let reply = SplineHandlesResult { curve: id, handles, derivative_handles, sketch: info, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

fn spline_reset_handles(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.spline.reset_handles";
    let id = str_(p, "curve").ok_or_else(|| bad(cmd, "`curve` must be a spline id"))?.to_string();
    let (removed, info) = edit(s, p, cmd, false, |sk, _| {
        let c = sk.curve_index(&id).ok_or_else(|| bad(cmd, format!("unknown curve `{id}`")))?;
        super::sketch_group::refuse_members(sk, std::slice::from_ref(&id), cmd)?;
        let (handles, polynomial) = match sk.curves.get(c) {
            Some(curve) => match &curve.kind {
                CurveKind::Spline { control: false, handles, .. } => (handles.clone(), curve.is_polynomial_fit_point_spline()),
                _ => return Err(bad(cmd, format!("`{id}` is not a fit-point spline"))),
            },
            None => return Err(bad(cmd, format!("unknown curve `{id}`"))),
        };
        let guides: Vec<usize> = sk
            .curves
            .iter()
            .enumerate()
            .filter_map(|(index, curve)| (curve.spline_handle_of.as_deref() == Some(id.as_str())).then_some(index))
            .collect();
        if guides.is_empty() {
            return Err(bad(cmd, format!("`{id}` has no tangent guides to reset")));
        }
        let solver_owned = sk.solver_owned_derivative_points();
        if !handles.iter().flatten().any(|handle| !solver_owned.contains(handle)) {
            return Err(bad(cmd, format!("`{id}` has no editable derivative handles to reset")));
        }
        let derivative_points: std::collections::BTreeSet<usize> = handles.iter().flatten().copied().collect();
        let removed: Vec<String> = if polynomial {
            Vec::new()
        } else {
            handles.iter().flatten().filter_map(|handle| sk.points.get(*handle).map(|point| point.id.clone())).collect()
        };
        sk.reset_spline_derivative_handles(c).map_err(|error| bad(cmd, error.to_string()))?;
        sk.remove_curves(&guides);
        if polynomial {
            sk.constraints.retain(|constraint| !derivative_points.iter().any(|point| constraint.kind.refers_to_point(*point)));
        }
        if removed.iter().any(|handle| sk.resolve_point(handle).is_some()) {
            return Err(bad(cmd, format!("`{id}`'s tangent handles could not be removed")));
        }
        Ok(removed)
    })?;
    let reply = SplineResetHandlesResult { curve: id, removed, sketch: info, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

fn spline_reverse(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.spline.reverse";
    let id = str_(p, "curve").ok_or_else(|| bad(cmd, "`curve` must be a spline id"))?.to_string();
    // A drawing's sheet sketch has no offset curves, and its edit may not change the design.
    let design_sketch = if s.sheet_sketching() { None } else { Some(super::sketch_store::target(s, p, cmd)?) };
    let ((), info) = edit(s, p, cmd, false, |sk, doc| {
        let c = sk.curve_index(&id).ok_or_else(|| bad(cmd, format!("unknown curve `{id}`")))?;
        sk.reverse_spline(c).map_err(|e| bad(cmd, e.to_string()))?;
        // An offset curve on a face keeps to a side along this spline: it stays where it is.
        if let Some(sketch) = design_sketch {
            solidcraft_doc::project::turn_offset_sides(doc, sketch, &id);
        }
        Ok(())
    })?;
    let reply = SplineReverseResult { curve: id, sketch: info, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

fn conic(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.conic";
    let on_sheet = s.sheet_sketching();
    let rho = super::sketch::number_or(p, "rho", 0.5, cmd)?;
    if !(rho > 1e-6 && rho < 1.0 - 1e-6) {
        return Err(bad(cmd, "`rho` must be between 0 and 1"));
    }
    let p = &super::sketch_project::snap_points(s, p, cmd)?;
    let (out, info) = edit_untied(s, p, cmd, |sk, doc| {
        let mut idx = Vec::new();
        for k in ["start", "end", "apex"] {
            let a = req_parg_in(sk, doc, p, k, cmd, on_sheet)?;
            idx.push(match a.idx() {
                Some(i) => i,
                None => sk.add_point(a.pos(), None)?,
            });
        }
        let (a, b, x) = (idx[0], idx[1], idx[2]);
        // A point given as coordinates is a new point each time, so the same place twice has to
        // be caught by where it is, not by which point it is.
        let at = |i: usize| sk.point(i).unwrap_or_default();
        if a == b || a == x || b == x || at(a).dist(at(b)) < 1e-9 || at(a).dist(at(x)) < 1e-9 || at(b).dist(at(x)) < 1e-9 {
            return Err(bad(cmd, "start, end and apex must differ"));
        }
        let c = sk.add_curve(CurveKind::Conic { a, b, apex: x, rho }, None)?;
        mark_construction(sk, &[c], p);
        Ok((ids_of(sk, &[c]), Vec::new()))
    })?;
    drawn(out, info)
}

fn midpoint_line(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.line.midpoint";
    let on_sheet = s.sheet_sketching();
    let end = req_vec2(cmd, p, "end")?;
    let p = &super::sketch_project::snap_points(s, p, cmd)?;
    let (out, info) = edit(s, p, cmd, false, |sk, doc| {
        let m = req_parg_in(sk, doc, p, "mid", cmd, on_sheet)?;
        let start = m.pos() * 2.0 - end;
        if start.dist(end) < 1e-9 {
            return Err(bad(cmd, "the end must differ from the midpoint"));
        }
        let l = sk.add_line(start, end, None, None, None)?;
        let mp = match m.idx() {
            Some(i) => i,
            None => sk.add_point(m.pos(), None)?,
        };
        let k = add_c(sk, ConstraintKind::Midpoint { p: mp, l })?;
        mark_construction(sk, &[l], p);
        Ok((ids_of(sk, &[l]), vec![k]))
    })?;
    drawn(out, info)
}

/// Direction leaving curve `ci` at its end point `pi` (continuing the curve past that end).
pub(super) fn leaving_dir(sk: &Sketch, ci: usize, pi: usize) -> Option<Vec2> {
    match sk.curves.get(ci)?.kind {
        CurveKind::Line { a, b } => {
            let (pa, pb) = (sk.point(a)?, sk.point(b)?);
            if pi == b {
                kernel_unit_between(pa, pb)
            } else if pi == a {
                kernel_unit_between(pb, pa)
            } else {
                None
            }
        }
        CurveKind::Arc { c, a, b } => {
            let (pc, q) = (sk.point(c)?, sk.point(pi)?);
            if pi == b {
                kernel_left_normal_between(pc, q)
            } else if pi == a {
                kernel_left_normal_between(q, pc)
            } else {
                None
            }
        }
        CurveKind::Spline { ref pts, .. } => {
            let at_end = if pts.last() == Some(&pi) {
                true
            } else if pts.first() == Some(&pi) {
                false
            } else {
                return None;
            };
            let spans = sk.exact_segs(ci)?;
            let span = if at_end { spans.last()? } else { spans.first()? };
            let derivative = span.derivative(if at_end { 1.0 } else { 0.0 });
            if at_end { kernel_unit_between(Vec2::ZERO, derivative) } else { kernel_unit_between(derivative, Vec2::ZERO) }
        }
        CurveKind::Conic { a, b, apex, .. } => {
            let x = sk.point(apex)?;
            if pi == b {
                kernel_unit_between(x, sk.point(b)?)
            } else if pi == a {
                kernel_unit_between(x, sk.point(a)?)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn kernel_unit_between(from: Vec2, to: Vec2) -> Option<Vec2> {
    solidcraft_kernel::planar::unit_between([from.x, from.y], [to.x, to.y]).map(|[x, y]| Vec2::new(x, y))
}

fn kernel_left_normal_between(from: Vec2, to: Vec2) -> Option<Vec2> {
    solidcraft_kernel::planar::left_normal_between([from.x, from.y], [to.x, to.y]).map(|[x, y]| Vec2::new(x, y))
}

/// The centre of the arc that leaves `start` in direction `dir` and ends at `end`, and whether it
/// runs counter-clockwise. `None` straight ahead (or back), where no arc does.
fn tangent_arc_centre(dir: Vec2, start: Vec2, end: Vec2) -> Option<(Vec2, bool)> {
    let n = dir.perp();
    let d = end - start;
    let den = 2.0 * n.dot(d);
    if den.abs() < 1e-9 * d.len().max(1e-9) || d.len() < 1e-9 {
        return None;
    }
    Some((start + n * (d.len2() / den), den > 0.0))
}

/// Whether an arc can leave curve `ci` square to it: a line can be held perpendicular to an arc,
/// two curves can't.
fn starts_square(sk: &Sketch, ci: usize) -> bool {
    matches!(sk.curves.get(ci).map(|c| &c.kind), Some(CurveKind::Line { .. }))
}

/// How an arc from point `start` on `curve` leaves it for a pointer that left that point toward
/// `to`: straight on or square to it, whichever is nearer. After a curve that isn't a line,
/// always straight on.
pub fn arc_start_toward(sk: &Sketch, curve: &str, start: &str, to: Vec2) -> Option<ArcStart> {
    let (ci, pi) = (sk.curve_index(curve)?, sk.resolve_point(start)?);
    let along = leaving_dir(sk, ci, pi)?;
    if !starts_square(sk, ci) {
        return Some(ArcStart::Tangent);
    }
    ArcStart::toward(along, to - sk.point(pi)?)
}

/// The arc `sketch.arc.tangent` would draw from point `start` on `curve` to `end`, leaving as
/// `leaves` says, alone in a sketch of its own for a preview. `None` where the command would
/// refuse.
pub fn tangent_arc_preview(sk: &Sketch, curve: &str, start: &str, leaves: ArcStart, end: Vec2) -> Option<Sketch> {
    let (ci, pi) = (sk.curve_index(curve)?, sk.resolve_point(start)?);
    let s0 = sk.point(pi)?;
    if leaves != ArcStart::Tangent && !starts_square(sk, ci) {
        return None;
    }
    let (center, ccw) = tangent_arc_centre(leaves.direction(leaving_dir(sk, ci, pi)?), s0, end)?;
    if !center.is_finite() {
        return None;
    }
    let mut out = Sketch::new();
    if ccw {
        out.add_arc(center, s0, end, [None; 3], None).ok()?;
    } else {
        out.add_arc(center, end, s0, [None; 3], None).ok()?;
        out.curves.first_mut()?.reversed = true;
    }
    Some(out)
}

/// The picked point, then any other point at the same place: a trimmed arc's end is its own
/// point, lying on the end of the curve that trimmed it, which is the one a click picks (#1485).
fn tangent_start_candidates(sk: &Sketch, picked: usize) -> Vec<usize> {
    let at = sk.point(picked).unwrap_or_default();
    let tol = 1e-6 * at.len().max(1.0);
    std::iter::once(picked).chain((0..sk.points.len()).filter(|&q| q != picked && sk.point(q).is_some_and(|x| x.dist(at) <= tol))).collect()
}

/// The first drawn curve (and which of the candidate points) a tangent arc can leave from.
fn tangent_start_curve(sk: &Sketch, candidates: &[usize]) -> Option<(usize, usize)> {
    candidates
        .iter()
        .find_map(|&q| sk.curves.iter().enumerate().find(|(i, c)| !c.construction && leaving_dir(sk, *i, q).is_some()).map(|(i, _)| (i, q)))
}

/// Whether `sketch.arc.tangent` can start at sketch point `start` (an id such as `l1.end`): the
/// end of a drawn line, arc or spline there. A tool asks before taking the click (#10653).
pub fn tangent_arc_starts_at(sk: &Sketch, start: &str) -> bool {
    sk.resolve_point(start).is_some_and(|picked| tangent_start_curve(sk, &tangent_start_candidates(sk, picked)).is_some())
}

/// The window switches its Line tool; the engine only checks what was asked.
fn segment_kind(_s: &mut Session, p: &Value) -> Result<Value> {
    let kind = SegmentKind::read(p.get("kind")).map_err(|why| bad("sketch.line.segment_kind", why))?;
    reply(SegmentKindResult { kind, switched: None, param_warnings: Vec::new() })
}

fn arc_tangent(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.arc.tangent";
    let on_sheet = s.sheet_sketching();
    let leaves = ArcDirection::read(p.get("direction")).map_err(|why| bad(cmd, why))?.start();
    // An id ends the arc on that point, so a chain can close; coordinates make a new point.
    let end_ref = p.get("end").and_then(Value::as_str);
    let at = if end_ref.is_some() { None } else { Some(req_vec2(cmd, p, "end")?) };
    let (out, info) = edit_untied(s, p, cmd, |sk, doc| {
        let (end, end_point) = match (end_ref, at) {
            (Some(r), _) => {
                let q = sk.resolve_point(r).ok_or_else(|| bad(cmd, format!("unknown sketch point `{r}`")))?;
                (sk.point(q).ok_or_else(|| bad(cmd, format!("unknown sketch point `{r}`")))?, Some(q))
            }
            (None, Some(at)) => (at, None),
            (None, None) => return Err(bad(cmd, "missing `end`")),
        };
        // A snapped place that is no point yet (`on:l3:…` on a line, `mid:l1` at its middle: a
        // click between a line's ends) is no end to start from: said so, not as an unknown point
        // (#10653). Point ids (`l1.end`, `p3`, `origin`) have no colon.
        let not_an_end = || bad(cmd, "`start` must be the end point of a line or arc");
        if str_(p, "start").is_some_and(|start| start.contains(':')) {
            return Err(not_an_end());
        }
        let st = req_parg_in(sk, doc, p, "start", cmd, on_sheet)?;
        let picked = st.idx().ok_or_else(not_an_end)?;
        let candidates = tangent_start_candidates(sk, picked);
        let (ci, pi) = match str_(p, "curve") {
            Some(id) => {
                let ci = sk.curve_index(id).ok_or_else(|| bad(cmd, format!("unknown curve `{id}`")))?;
                let pi = candidates
                    .iter()
                    .copied()
                    .find(|&q| leaving_dir(sk, ci, q).is_some())
                    .ok_or_else(|| bad(cmd, "`start` is not an end of that curve"))?;
                (ci, pi)
            }
            None => tangent_start_curve(sk, &candidates).ok_or_else(|| bad(cmd, "no line or arc ends at `start`"))?,
        };
        if leaves != ArcStart::Tangent && !starts_square(sk, ci) {
            return Err(bad(cmd, "only an arc from the end of a line can leave square to it: use the tangent `direction`"));
        }
        let t = leaves.direction(leaving_dir(sk, ci, pi).ok_or_else(|| bad(cmd, "`start` is not an end of that curve"))?);
        let s0 = st.pos();
        let (center, ccw) = tangent_arc_centre(t, s0, end).ok_or_else(|| bad(cmd, "the end is straight ahead: draw a line instead"))?;
        let a = if ccw {
            sk.add_arc(center, s0, end, [None, Some(pi), end_point], None)?
        } else {
            // Stored counter-clockwise from the end and reversed. The new point is the arc's end
            // as drawn and is named so: left to `add_arc` it would take the stored start's name,
            // `<id>.start`, and that id would then be found before the arc's drawn start (#28343).
            let id = sk.fresh("a")?;
            let end_point = match end_point {
                Some(q) => q,
                // A name something else already has gives way to a numbered one, as `add_arc` does.
                None => match sk.add_point(end, Some(&format!("{id}.end"))) {
                    Ok(q) => q,
                    Err(_) => sk.add_point(end, None)?,
                },
            };
            let a = sk.add_arc(center, end, s0, [None, Some(end_point), Some(pi)], Some(&id))?;
            if let Some(c) = sk.curves.get_mut(a) {
                c.reversed = true;
            }
            a
        };
        let held = match leaves {
            ArcStart::Tangent => ConstraintKind::Tangent { a: ci, b: a },
            // Square to the line, the arc's centre is on that line, which is what this holds.
            ArcStart::Left | ArcStart::Right => ConstraintKind::Perpendicular { a: ci, b: a },
        };
        let k = add_c(sk, held)?;
        Ok((ids_of(sk, &[a]), vec![k]))
    })?;
    drawn(out, info)
}

/// Initial radius for a circle near `at` touching the curves: the mean distance to them.
fn guess_radius(sk: &Sketch, curves: &[usize], at: Vec2) -> f64 {
    let ds: Vec<f64> = curves.iter().filter_map(|c| sk.shape(*c)).map(|sh| sh.project(at).dist(at)).collect();
    let r = ds.iter().sum::<f64>() / ds.len().max(1) as f64;
    if r.is_finite() && r > 1e-6 { r } else { 1.0 }
}

/// Where the centre of a circle of radius `d` touching `sh` can lie: the line moved `d` to either
/// side, or the circle grown and shrunk by `d` (arcs as their full circle).
fn centre_paths(sh: &Shape, d: f64) -> Vec<Shape> {
    match *sh {
        Shape::Line { a, b } => {
            (b - a).normalized().map(|u| [d, -d].map(|s| Shape::Line { a: a + u.perp() * s, b: b + u.perp() * s }).to_vec()).unwrap_or_default()
        }
        Shape::Round { c, r, .. } => [r + d, (r - d).abs()]
            .into_iter()
            .filter(|x| *x > 1e-12)
            .map(|r| Shape::Round { c, r, start: 0.0, sweep: std::f64::consts::TAU })
            .collect(),
    }
}

/// The centre nearest `near` of a circle of radius `r` touching curves `a` and `b` (#3141): the
/// solver starts from the answer instead of from the click, which lies on a curve, where the
/// tangency has no side yet and the solve fails or moves the curves.
fn tangent_centre(sk: &Sketch, a: usize, b: usize, r: f64, near: Vec2) -> Option<Vec2> {
    let (sa, sb) = (sk.shape(a)?, sk.shape(b)?);
    let mut best: Option<Vec2> = None;
    for x in centre_paths(&sa, r) {
        for y in centre_paths(&sb, r) {
            for q in solidcraft_sketch::intersections_within(&x, &y, 1e-9 * (1.0 + r)) {
                if q.x.is_finite() && q.y.is_finite() && best.is_none_or(|b| q.dist(near) < b.dist(near)) {
                    best = Some(q);
                }
            }
        }
    }
    best
}

fn tangent_curves(sk: &Sketch, p: &Value, cmd: &str, n: usize) -> Result<Vec<usize>> {
    let ids = string_list(cmd, p, "curves")?;
    if ids.len() != n {
        return Err(bad(cmd, format!("`curves` must list {n} curves")));
    }
    ids.iter().map(|id| sk.curve_index(id).ok_or_else(|| bad(cmd, format!("unknown curve `{id}`")))).collect()
}

/// A circle tangent to `curves`, solved from a start near `near`.
fn tangent_circle(s: &mut Session, p: &Value, cmd: &str, n: usize, radius: Option<String>) -> Result<Value> {
    let near = req_vec2(cmd, p, "near")?;
    let on_sheet = s.sheet_sketching();
    let (out, info) = edit(s, p, cmd, true, |sk, doc| {
        let cs = tangent_curves(sk, p, cmd, n)?;
        let r0 = match &radius {
            Some(e) => {
                super::sketch::drawn_value(doc, e, solidcraft_doc::expr::Kind::Length, on_sheet).map_err(|e| bad(cmd, format!("radius: {e}")))?
            }
            None => guess_radius(sk, &cs, near),
        };
        if !(r0 > 1e-9 && r0 < 1e8) {
            return Err(bad(cmd, "radius must be positive"));
        }
        // Start where the circle already touches when that can be worked out (two curves and a
        // radius), so that only the new circle moves.
        let start = match cs.as_slice() {
            [a, b] if radius.is_some() => tangent_centre(sk, *a, *b, r0, near).unwrap_or(near),
            _ => near,
        };
        let first_new = sk.points.len();
        let c = sk.add_circle(start, r0, None, None)?;
        let mut cons = Vec::new();
        for k in &cs {
            cons.push(add_c(sk, ConstraintKind::Tangent { a: *k, b: c })?);
        }
        if let Some(e) = &radius {
            let pname = if on_sheet { e.to_string() } else { doc.new_model_param(e, &super::sketch::drawn_unit(doc, e))? };
            let k = sk.add_constraint(ConstraintKind::Radius { c, value: r0 }, Some(pname))?;
            cons.push(k);
        }
        solve_new_only(sk, first_new);
        Ok((ids_of(sk, &[c]), cons))
    })?;
    if info["solved"] != json!(true) {
        return Err(bad(cmd, "no tangent circle there"));
    }
    drawn(out, info)
}

fn circle_tan_tan(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.circle.two_tangent";
    let r = match (crate::params::expr(p, "radius"), num(p, "diameter")) {
        // A bare number typed as text reads in the design's unit, as in `sketch.dimension`.
        (Some(r), _) if p.get("radius").is_some_and(Value::is_string) => s.doc.with_design_unit(r.as_str(), solidcraft_doc::expr::Kind::Length),
        (Some(r), _) => r.into_string(),
        (None, Some(d)) => format!("{}", d / 2.0),
        _ => return Err(bad(cmd, "needs `radius` or `diameter`")),
    };
    tangent_circle(s, p, cmd, 2, Some(r))
}

fn circle_three_tan(s: &mut Session, p: &Value) -> Result<Value> {
    tangent_circle(s, p, "sketch.circle.three_tangent", 3, None)
}

fn slot_center_point(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.slot.center_point";
    let ((c, ec), (e, ee)) = (placed_arg(s, p, "center", cmd)?, placed_arg(s, p, "end", cmd)?);
    let (w, driven) = slot_width(s, p, cmd)?;
    // The arc at `end` is the second one the slot draws (at its `c1`).
    let placed = SlotPlaced { centres: [PointExprs::default(), ee], middle: ec, ..SlotPlaced::default() };
    reply(slot_parts(s, p, cmd, c * 2.0 - e, e, w, driven.as_deref(), placed)?)
}

/// Arc slot around `o` (centre-line radius `r`) from angle `t0` sweeping `sweep` (> 0).
///
/// Its middle (#7908) is the middle of the construction centre arc: a point on that arc with
/// construction chords to both cap centres held equal, so it stays halfway along the arc however
/// the slot is edited or dragged. On the arc's circle equal chords leave two places (the middle
/// and the point opposite); the solver keeps the one it is drawn at. The middle adds no freedom.
/// `width` is the slot's width and, when it names parameters, its expression ([`slot_width`]).
fn arc_slot(s: &mut Session, p: &Value, cmd: &str, o: Vec2, r: f64, t0: f64, sweep: f64, width: (f64, Option<String>)) -> Result<Value> {
    let (w, driven) = width;
    let h = w / 2.0;
    if h >= r {
        return Err(bad(cmd, "the slot is wider than its centre arc's diameter"));
    }
    if !(sweep > 1e-6 && sweep < std::f64::consts::TAU - 1e-6) {
        return Err(bad(cmd, "the centre arc must have a length"));
    }
    let t1 = t0 + sweep;
    let at = |t: f64, rr: f64| o + Vec2::from_angle(t) * rr;
    let mut centre_arc = None;
    let mut middle = None;
    let (out, info) = edit(s, p, cmd, false, |sk, doc| {
        let oc = sk.add_point(o, None)?;
        let ps = sk.add_point(at(t0, r), None)?;
        let pe = sk.add_point(at(t1, r), None)?;
        // The middle comes before the side ends: the rank analysis then takes its two
        // constraints on its own coordinates before the cap tangencies (which hold only to the
        // solve's accuracy) and counts the slot's freedom as without it. After the centre-line
        // ends, so `locate` still places the slot by its centre, start and end.
        let mid = sk.add_point(at(t0 + sweep / 2.0, r), None)?;
        let (os, is) = (sk.add_point(at(t0, r + h), None)?, sk.add_point(at(t0, r - h), None)?);
        let (oe, ie) = (sk.add_point(at(t1, r + h), None)?, sk.add_point(at(t1, r - h), None)?);
        let outer = sk.add_arc(o, at(t0, r + h), at(t1, r + h), [Some(oc), Some(os), Some(oe)], None)?;
        let inner = sk.add_arc(o, at(t0, r - h), at(t1, r - h), [Some(oc), Some(is), Some(ie)], None)?;
        let cap_e = sk.add_arc(at(t1, r), at(t1, r + h), at(t1, r - h), [Some(pe), Some(oe), Some(ie)], None)?;
        let cap_s = sk.add_arc(at(t0, r), at(t0, r - h), at(t0, r + h), [Some(ps), Some(is), Some(os)], None)?;
        let centre = sk.add_arc(o, at(t0, r), at(t1, r), [Some(oc), Some(ps), Some(pe)], None)?;
        if let Some(c) = sk.curves.get_mut(centre) {
            c.construction = true;
            centre_arc = Some(c.id.clone());
        }
        // Each cap is tangent to both concentric sides, so its radius is half the gap between
        // them: the two caps are equal without an Equal, which would only be redundant (#8355).
        let mut cons = Vec::new();
        for (a, b) in [(outer, cap_e), (inner, cap_e), (outer, cap_s), (inner, cap_s)] {
            cons.push(add_c(sk, ConstraintKind::Tangent { a, b })?);
        }
        cons.push(add_c(sk, ConstraintKind::PointOnCurve { p: mid, c: centre })?);
        let (to_s, to_e) = (sk.add_line_pts(mid, ps, None)?, sk.add_line_pts(mid, pe, None)?);
        for l in [to_s, to_e] {
            if let Some(c) = sk.curves.get_mut(l) {
                c.construction = true;
            }
        }
        cons.push(add_c(sk, ConstraintKind::Equal { a: to_s, b: to_e })?);
        cons.extend(slot_width_dimension(sk, doc, cap_e, w, driven.as_deref())?);
        middle = sk.points.get(mid).map(|q| q.id.clone());
        Ok((ids_of(sk, &[outer, cap_e, inner, cap_s]), cons))
    })?;
    reply(ArcSlotResult { drawn: drawn_result(out, info), centre_arc, middle })
}

fn arc_slot_three(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.slot.arc_three_point";
    let (a, t, b) = (req_vec2(cmd, p, "start")?, req_vec2(cmd, p, "through")?, req_vec2(cmd, p, "end")?);
    let w = slot_width(s, p, cmd)?;
    let (o, r) = circumcircle(a, t, b).ok_or_else(|| bad(cmd, "the points are collinear"))?;
    let ang = |q: Vec2| (q - o).angle();
    let span = |from: f64, to: f64| (to - from).rem_euclid(std::f64::consts::TAU);
    // Counter-clockwise from start must pass the through point; otherwise go from the end.
    let (t0, sweep) = if span(ang(a), ang(t)) < span(ang(a), ang(b)) { (ang(a), span(ang(a), ang(b))) } else { (ang(b), span(ang(b), ang(a))) };
    arc_slot(s, p, cmd, o, r, t0, sweep, w)
}

fn arc_slot_center(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.slot.arc_center";
    let (o, a) = (req_vec2(cmd, p, "center")?, req_vec2(cmd, p, "start")?);
    let w = slot_width(s, p, cmd)?;
    let r = o.dist(a);
    if r < 1e-9 {
        return Err(bad(cmd, "the points must differ from the centre"));
    }
    let t0 = (a - o).angle();
    let sweep = if p.get("sweep").is_some() {
        num(p, "sweep").ok_or_else(|| bad(cmd, "`sweep` must be finite degrees"))?.to_radians()
    } else {
        let b = req_vec2(cmd, p, "end")?;
        if o.dist(b) < 1e-9 {
            return Err(bad(cmd, "the points must differ from the centre"));
        }
        ((b - o).angle() - t0).rem_euclid(std::f64::consts::TAU)
    };
    arc_slot(s, p, cmd, o, r, t0, sweep, w)
}

/// Solve moving only the points from `first_new` on (the geometry a tool just made), so the
/// existing drawing stays put when the new entities alone can satisfy the constraints. Falls
/// back to leaving everything to the normal solve.
pub(super) fn solve_new_only(sk: &mut Sketch, first_new: usize) {
    let mut trial = sk.clone();
    for (i, p) in trial.points.iter_mut().enumerate() {
        if i < first_new {
            p.fixed = true;
        }
    }
    if solidcraft_sketch::solve(&mut trial).ok() {
        for (p, t) in sk.points.iter_mut().zip(&trial.points).skip(first_new) {
            p.pos = t.pos;
        }
        for (c, t) in sk.curves.iter_mut().zip(&trial.curves) {
            if let (CurveKind::Circle { r, .. }, CurveKind::Circle { r: tr, .. }) = (&mut c.kind, &t.kind) {
                *r = *tr;
            }
        }
    }
}

#[cfg(test)]
mod blend_tests {
    use cad_values::{Seg2, Vec2};
    use serde_json::{Value, json};
    use solidcraft_geom::prelude::*;
    use solidcraft_sketch::CurveKind;

    use crate::Session;

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        match s.execute(id, &p) {
            Ok(v) => v,
            Err(e) => panic!("{id} {p}: {e}"),
        }
    }

    fn ids(v: &Value) -> Vec<String> {
        v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
    }

    fn new_sketch() -> Session {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        s
    }

    fn sketch(s: &Session) -> solidcraft_sketch::Sketch {
        let id = s.active_sketch.unwrap();
        s.model.state().sketch(id).unwrap().sketch.clone()
    }

    #[test]
    fn degree_five_fit_clicks_preserve_cubic_shape_and_drag_sets_tangent() {
        let mut s = new_sketch();
        let points = json!([[0., 0.], [10., 8.], [20., 0.]]);
        let cubic = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": points}))["curves"])[0].clone();
        let quintic = ids(&run(&mut s, "sketch.spline.fit_point_5", json!({"points": points}))["curves"])[0].clone();
        let sk = sketch(&s);
        let a = sk.exact_segs(sk.curve_index(&cubic).unwrap()).unwrap();
        let b = sk.exact_segs(sk.curve_index(&quintic).unwrap()).unwrap();
        assert_eq!(a.len(), b.len());
        for (a, b) in a.iter().zip(&b) {
            assert!(matches!(b, Seg2::Bezier { .. }));
            for t in [0., 0.2, 0.5, 0.8, 1.] {
                assert!(a.point_at(t).dist(b.point_at(t)) < 1e-9, "click-only shape differs at {t}");
            }
        }
        let mut derivative_handles = {
            let sk = sketch(&s);
            let spline = sk.curve_index(&quintic).unwrap();
            let CurveKind::Spline { handles, .. } = &sk.curves[spline].kind else { panic!("expected a polynomial spline") };
            handles
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|handle| {
                            let point = sk.point(*handle).unwrap();
                            [point.x, point.y]
                        })
                        .collect()
                })
                .collect::<Vec<Vec<[f64; 2]>>>()
        };
        derivative_handles[0][0] = [0., 5.];
        let dragged =
            ids(&run(&mut s, "sketch.spline.fit_point_5", json!({"points": points, "derivative_handles": derivative_handles}))["curves"])[0].clone();
        let sk = sketch(&s);
        let c = sk.exact_segs(sk.curve_index(&dragged).unwrap()).unwrap();
        let d = c[0].derivatives(0., 1).unwrap()[0];
        assert!(d.y > 0. && d.x.abs() < 1e-9);
        assert!(c[0].point_at(0.5).dist(a[0].point_at(0.5)) > 1e-3);
    }

    #[test]
    fn degree_five_derivative_handles_preserve_then_change_endpoint_curvature() {
        let mut s = new_sketch();
        let id = ids(&run(&mut s, "sketch.spline.fit_point_5", json!({"points": [[0., 0.], [10., 8.], [20., 0.]]}))["curves"])[0].clone();
        let before_sketch = sketch(&s);
        let before = before_sketch.exact_segs(before_sketch.curve_index(&id).unwrap()).unwrap();
        let reply = run(&mut s, "sketch.spline.handles", json!({"curve": id}));
        let handles = reply["derivative_handles"][0].as_array().unwrap();
        let acceleration = handles[1].as_str().unwrap().to_string();
        let saved = sketch(&s);
        let unchanged = saved.exact_segs(saved.curve_index(&id).unwrap()).unwrap();
        for (old, new) in before.iter().zip(&unchanged) {
            for t in [0., 0.25, 0.5, 0.75, 1.] {
                assert!(old.point_at(t).dist(new.point_at(t)) < 1e-9);
            }
        }
        let start = saved.point(saved.resolve_point(&acceleration).unwrap()).unwrap();
        run(&mut s, "sketch.drag", json!({"entity": acceleration, "from": [start.x, start.y], "to": [start.x, start.y + 2.]}));
        run(&mut s, "sketch.drag_end", json!({}));
        let changed = sketch(&s);
        let circles = changed.spline_osculating_circles(changed.curve_index(&id).unwrap()).unwrap();
        assert!(circles.first().is_some_and(Option::is_some), "dragging the acceleration tip creates endpoint curvature");
        let pieces = changed.exact_segs(changed.curve_index(&id).unwrap()).unwrap();
        assert!(pieces[0].point_at(0.5).dist(before[0].point_at(0.5)) > 1e-3);
        assert!(pieces[0].derivative(0.).dist(before[0].derivative(0.)) < 1e-8);
    }

    #[test]
    fn degree_five_split_command_keeps_shared_fit_point_and_exact_shape() {
        let mut s = new_sketch();
        let id = ids(&run(
            &mut s,
            "sketch.spline.fit_point_5",
            json!({
                "points": [[0., 0.], [8., 5.], [16., -2.], [25., 7.], [34., 1.]]
            }),
        )["curves"])[0]
            .clone();
        let before_sketch = sketch(&s);
        let curve = before_sketch.curve_index(&id).unwrap();
        let CurveKind::Spline { pts, .. } = &before_sketch.curves[curve].kind else { panic!("spline") };
        let point = before_sketch.points[pts[2]].id.clone();
        let before = before_sketch.exact_segs(curve).unwrap();
        let reply = run(&mut s, "sketch.spline.split", json!({"curve": id, "point": point}));
        let halves = ids(&reply["curves"]);
        assert_eq!(halves.len(), 2);
        assert_eq!(halves[0], id);
        let changed = sketch(&s);
        let joined = halves.iter().flat_map(|name| changed.exact_segs(changed.curve_index(name).unwrap()).unwrap()).collect::<Vec<_>>();
        assert_eq!(before.len(), joined.len());
        for (old, new) in before.iter().zip(joined.iter()) {
            for t in [0., 0.25, 0.5, 0.75, 1.] {
                assert!(old.point_at(t).dist(new.point_at(t)) < 1e-7);
            }
        }
        let (left, right) = (changed.curve_index(&halves[0]).unwrap(), changed.curve_index(&halves[1]).unwrap());
        let (CurveKind::Spline { pts: a, handles: ah, .. }, CurveKind::Spline { pts: b, handles: bh, .. }) =
            (&changed.curves[left].kind, &changed.curves[right].kind)
        else {
            panic!("split halves")
        };
        assert_eq!(a.last(), b.first());
        assert_ne!(ah.last(), bh.first());
    }

    #[test]
    fn spline_conversion_commands_preserve_exact_shape() {
        let mut s = new_sketch();
        let control =
            ids(&run(&mut s, "sketch.spline.control_point", json!({"points": [[0., 0.], [10., 6.], [20., -4.], [30., 5.]]}))["curves"])[0].clone();
        let before_sketch = sketch(&s);
        let before = before_sketch.exact_segs(before_sketch.curve_index(&control).unwrap()).unwrap();
        let converted = run(&mut s, "sketch.spline.convert_to_fit_point", json!({"curve": control.clone()}));
        let converted_ids = ids(&converted["curves"]);
        assert_eq!(converted_ids.len(), 1);
        assert_eq!(converted_ids[0], control);
        let after_sketch = sketch(&s);
        let after = after_sketch.exact_segs(after_sketch.curve_index(&converted_ids[0]).unwrap()).unwrap();
        assert_eq!(before.len(), after.len());
        for (old, new) in before.iter().zip(&after) {
            for t in [0.0, 0.2, 0.5, 0.8, 1.0] {
                assert!(old.point_at(t).dist(new.point_at(t)) < 1e-8);
            }
        }
        assert!(matches!(
            &after_sketch.curves[after_sketch.curve_index(&converted_ids[0]).unwrap()].kind,
            CurveKind::Spline { control: false, degree: 5, .. }
        ));

        let cubic = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": [[0., 0.], [10., 8.], [20., 0.]]}))["curves"])[0].clone();
        let before_sketch = sketch(&s);
        let before = before_sketch.exact_segs(before_sketch.curve_index(&cubic).unwrap()).unwrap();
        run(&mut s, "sketch.spline.convert_to_polynomial", json!({"curve": cubic.clone()}));
        let after_sketch = sketch(&s);
        let after = after_sketch.exact_segs(after_sketch.curve_index(&cubic).unwrap()).unwrap();
        assert_eq!(before.len(), after.len());
        for (old, new) in before.iter().zip(&after) {
            for t in [0.0, 0.2, 0.5, 0.8, 1.0] {
                assert!(old.point_at(t).dist(new.point_at(t)) < 1e-8);
            }
        }
        assert!(after_sketch.curves[after_sketch.curve_index(&cubic).unwrap()].is_polynomial_fit_point_spline());
    }

    #[test]
    fn spline_degree_differentiability_and_parameter_commands_update_the_spline() {
        let mut s = new_sketch();
        let id = ids(&run(&mut s, "sketch.spline.fit_point_5", json!({"points": [[0., 0.], [10., 8.], [20., 0.]]}))["curves"])[0].clone();
        run(&mut s, "sketch.spline.change_differentiability", json!({"curves": [id.clone()], "differentiability": 3}));
        let sk = sketch(&s);
        assert_eq!(sk.curves[sk.curve_index(&id).unwrap()].spline_differentiability(), 3);

        run(&mut s, "sketch.spline.change_degree", json!({"curves": [id.clone()], "degree": 7}));
        let sk = sketch(&s);
        let curve = &sk.curves[sk.curve_index(&id).unwrap()];
        assert!(matches!(&curve.kind, CurveKind::Spline { degree: 7, .. }));
        assert_eq!(curve.spline_differentiability(), 4);

        run(&mut s, "sketch.spline.change_degree", json!({"curves": [id.clone()], "degree": 3}));
        run(&mut s, "sketch.spline.change_differentiability", json!({"curves": [id.clone()], "differentiability": 1}));
        let mut sk = sketch(&s);
        let index = sk.curve_index(&id).unwrap();
        let curve = &sk.curves[index];
        assert!(matches!(&curve.kind, CurveKind::Spline { degree: 3, .. }));
        assert_eq!(curve.spline_differentiability(), 1);
        let before = sk.fit_point_parameters(index).unwrap();
        run(&mut s, "sketch.spline.parameter_interval", json!({"curve": id.clone(), "span": 0, "interval": 2.0}));
        sk = sketch(&s);
        let after = sk.fit_point_parameters(sk.curve_index(&id).unwrap()).unwrap();
        assert!((after[1] - after[0] - 2.0).abs() < 1e-12);
        assert_ne!(before, after);
    }

    #[test]
    fn spline_join_command_keeps_adjacent_straight_spans() {
        let mut s = new_sketch();
        let left = ids(&run(&mut s, "sketch.spline.fit_point_5", json!({"points": [[0., 0.], [10., 0.]]}))["curves"])[0].clone();
        let left_sketch = sketch(&s);
        let left_curve = left_sketch.curve_index(&left).unwrap();
        let CurveKind::Spline { pts, .. } = &left_sketch.curves[left_curve].kind else { panic!("expected a spline") };
        let joint = left_sketch.points[*pts.last().unwrap()].id.clone();
        let right = ids(&run(&mut s, "sketch.spline.fit_point_5", json!({"points": [joint.clone(), [20., 0.]]}))["curves"])[0].clone();
        let before_sketch = sketch(&s);
        let before: Vec<_> = [left.as_str(), right.as_str()]
            .into_iter()
            .flat_map(|id| before_sketch.exact_segs(before_sketch.curve_index(id).unwrap()).unwrap())
            .collect();
        let joined = run(&mut s, "sketch.spline.join", json!({"a": left.clone(), "b": right, "point": joint}));
        let joined_ids = ids(&joined["curves"]);
        assert_eq!(joined_ids.len(), 1);
        assert_eq!(joined_ids[0], left);
        let after_sketch = sketch(&s);
        let after = after_sketch.exact_segs(after_sketch.curve_index(&joined_ids[0]).unwrap()).unwrap();
        assert_eq!(before.len(), after.len());
        for (old, new) in before.iter().zip(&after) {
            for t in [0.0, 0.2, 0.5, 0.8, 1.0] {
                assert!(old.point_at(t).dist(new.point_at(t)) < 1e-8);
            }
        }
    }

    #[test]
    fn spline_control_polygon_constraints_move_the_real_control_points() {
        let mut s = new_sketch();
        let sketch_id = s.active_sketch.unwrap();
        run(&mut s, "parameters.add", json!({"name":"leg","expression":"20 mm"}));
        let spline = ids(&run(&mut s, "sketch.spline.control_point", json!({"points":["origin",[10,2],[20,15],[30,10]]}))["curves"])[0].clone();
        let sides = ids(&run(&mut s, "sketch.spline.control_polygon", json!({"curve":spline}))["curves"]);
        assert_eq!(sides.len(), 3);
        let sk = sketch(&s);
        let point = sk.points[sk.resolve_point(&format!("{}.end", sides[0])).unwrap()].id.clone();
        run(&mut s, "sketch.construction", json!({"points":[point],"value":true}));
        assert!(sketch(&s).points.iter().any(|p| p.id == point && p.construction));
        let before = s.doc.to_json();
        assert!(s.execute("sketch.spline.control_polygon", &json!({"curve":spline})).is_err());
        assert!(s.execute("sketch.construction", &json!({"curves":[sides[0]],"points":[point],"value":false})).is_err());
        assert_eq!(s.doc.to_json(), before);
        run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line":sides[0],"mode":"horizontal"}));
        run(&mut s, "sketch.dimension", json!({"entities":[sides[0]],"type":"length","value":"leg"}));
        let check = |s: &Session, length: f64| {
            let st = s.model.state();
            let solved = st.sketch(sketch_id).unwrap();
            let sk = &solved.sketch;
            let CurveKind::Spline { pts, .. } = &sk.curves[sk.curve_index(&spline).unwrap()].kind else { panic!("expected a spline") };
            let guide = &sk.curves[sk.curve_index(&sides[0]).unwrap()];
            assert!(guide.construction && matches!(guide.kind, CurveKind::Line { a, b } if a == pts[0] && b == pts[1]));
            let point = sk.point(pts[1]).unwrap();
            assert!((point.x.abs() - length).abs() < 1e-6 && point.y.abs() < 1e-6, "{point:?}");
            assert!(solved.profiles.is_empty(), "construction lines never form profiles");
        };
        check(&s, 20.0);
        run(&mut s, "sketch.finish", json!({}));
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        run(&mut reopened, "parameters.change", json!({"name":"leg","expression":"25 mm"}));
        check(&reopened, 25.0);
        run(&mut reopened, "sketch.edit", json!({"sketch":sketch_id}));
        run(&mut reopened, "sketch.delete", json!({"entities":[spline]}));
        assert!(reopened.model.state().sketch(sketch_id).unwrap().sketch.curves.is_empty());
    }

    #[test]
    fn control_polygon_visibility_keeps_its_dimension_and_shape() {
        let mut s = new_sketch();
        let spline =
            ids(&run(&mut s, "sketch.spline.control_point", json!({"points":[[0,0],[0,20],[30,20],[30,0]],"control_polygon":true}))["curves"])[0]
                .clone();
        let sk = sketch(&s);
        let (index, side) =
            sk.curves.iter().enumerate().find(|(_, curve)| curve.spline_control_polygon_of.as_deref() == Some(spline.as_str())).unwrap();
        let side = side.id.clone();
        assert!(crate::view::sketch_curve_visible(&sk, index));
        run(&mut s, "sketch.dimension", json!({"entities":[side],"type":"length","value":"25 mm"}));
        let visible = sketch(&s);
        run(&mut s, "sketch.options", json!({"show_control_polygons":false}));
        let hidden = sketch(&s);
        assert!(!crate::view::sketch_curve_visible(&hidden, index));
        assert_eq!(visible.points, hidden.points);
        assert_eq!(visible.curves, hidden.curves);
        assert_eq!(visible.constraints, hidden.constraints);
        run(&mut s, "sketch.options", json!({"show_control_polygons":true}));
        assert!(crate::view::sketch_curve_visible(&sketch(&s), index));
    }

    /// #6502: Reset legacy tangent handles and restore the natural spline.
    #[test]
    fn reset_tangent_handles_gives_back_the_spline_through_its_fit_points() {
        let mut s = new_sketch();
        let spline_id =
            ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": [[-40, 0], [-15, 20], [15, -10], [40, 10]]}))["curves"])[0].clone();
        assert!(s.execute("sketch.spline.reset_handles", &json!({"curve": spline_id})).is_err(), "nothing to reset yet");
        let constraints = sketch(&s).constraints.len();
        let points = sketch(&s).points.len();
        let given = run(&mut s, "sketch.spline.handles", json!({"curve": spline_id}));
        let turned = given["handles"][1].as_str().unwrap().to_string();
        let at = {
            let sk = sketch(&s);
            sk.resolve_point(&turned).and_then(|i| sk.point(i)).unwrap()
        };
        run(&mut s, "sketch.drag", json!({"entity": turned, "from": [at.x, at.y], "to": [at.x - 3.0, at.y + 8.0]}));
        run(&mut s, "sketch.drag_end", json!({}));
        let guide = sketch(&s).curves.iter().find(|c| c.spline_handle_of.as_deref() == Some(spline_id.as_str())).unwrap().id.clone();
        run(&mut s, "sketch.dimension", json!({"entities": [guide], "value": 6}));
        assert!(sketch(&s).constraints.len() > constraints, "the guide is dimensioned");
        // The dimension may move the fit point too; the reset keeps the fit points where they are.
        let fit_before: Vec<Vec2> = {
            let sk = sketch(&s);
            let CurveKind::Spline { pts, .. } = &sk.curves[sk.curve_index(&spline_id).unwrap()].kind else { panic!("a fit spline") };
            pts.iter().map(|p| sk.point(*p).unwrap()).collect()
        };

        let reset = run(&mut s, "sketch.spline.reset_handles", json!({"curve": spline_id}));
        assert_eq!(reset["removed"].as_array().map(Vec::len), Some(4), "{reset}");
        let sk = sketch(&s);
        let CurveKind::Spline { pts, handles, .. } = &sk.curves[sk.curve_index(&spline_id).unwrap()].kind else { panic!("a fit spline") };
        assert!(handles.is_empty(), "legacy tangent handles are removed");
        assert!(sk.curves.iter().all(|c| c.spline_handle_of.is_none()), "no tangent lines left");
        assert!(
            reset["removed"].as_array().unwrap().iter().all(|h| sk.resolve_point(h.as_str().unwrap()).is_none()),
            "removed handle points are gone"
        );
        assert_eq!(sk.points.len(), points);
        assert_eq!(sk.constraints.len(), constraints, "the guide's dimension went with it");
        let fit_after: Vec<Vec2> = pts.iter().map(|p| sk.point(*p).unwrap()).collect();
        assert_eq!(fit_after, fit_before, "the fit points stay");
        drop(sk);
        assert!(s.execute("sketch.spline.reset_handles", &json!({"curve": spline_id})).is_err(), "twice is refused");
        run(&mut s, "edit.undo", json!({}));
        let sk = sketch(&s);
        assert!(
            matches!(&sk.curves[sk.curve_index(&spline_id).unwrap()].kind, CurveKind::Spline { handles, .. } if handles.len() == 4),
            "undo restores the guide and handles"
        );
    }

    #[test]
    fn fit_spline_handles_are_visible_lines_and_accept_existing_constraints() {
        let mut s = new_sketch();
        let spline_id = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [8, 6], [17, 2], [25, 10]]}))["curves"])[0].clone();
        assert!(
            matches!(&sketch(&s).curves[sketch(&s).curve_index(&spline_id).unwrap()].kind, CurveKind::Spline { handles, .. } if handles.is_empty()),
            "no handles until asked"
        );
        let given = run(&mut s, "sketch.spline.handles", json!({"curve": spline_id}));
        assert_eq!(given["handles"].as_array().map(Vec::len), Some(4), "{given}");
        assert!(s.execute("sketch.spline.handles", &json!({"curve": spline_id})).is_err(), "twice is refused");
        let sk = sketch(&s);
        let spline_index = sk.curve_index(&spline_id).unwrap();
        let CurveKind::Spline { pts, handles, .. } = &sk.curves[spline_index].kind else { panic!("expected a fit spline") };
        assert_eq!(handles.len(), pts.len());
        let tangent_lines: Vec<_> = sk.curves.iter().filter(|curve| curve.spline_handle_of.as_deref() == Some(spline_id.as_str())).collect();
        assert_eq!(tangent_lines.len(), pts.len());
        assert!(tangent_lines.iter().all(|curve| curve.construction));
        let handle_id = tangent_lines[0].id.clone();
        let angle_handle_id = tangent_lines[1].id.clone();
        let final_handle = *handles.last().unwrap().first().unwrap();
        let final_fit_point = *pts.last().unwrap();
        assert!(
            matches!(tangent_lines.last().map(|curve| &curve.kind), Some(CurveKind::Line { a, b }) if *a == final_handle && *b == final_fit_point)
        );
        drop(sk);
        let before = s.doc.to_json();
        assert!(
            s.execute("sketch.trim", &json!({"curve": &handle_id, "at": [4, 3]})).is_err(),
            "a tangent construction line cannot be trimmed independently of its spline"
        );
        assert_eq!(s.doc.to_json(), before);

        let reference_id = ids(&run(&mut s, "sketch.line", json!({"points": [[40, 0], [40, 20]]}))["curves"])[0].clone();
        run(&mut s, "sketch.constraint.perpendicular", json!({"a": handle_id, "b": reference_id}));
        let solved = sketch(&s);
        let handle = solved.curve_index(&handle_id).unwrap();
        let reference = solved.curve_index(&reference_id).unwrap();
        let direction = |index: usize| match solved.curves[index].kind {
            CurveKind::Line { a, b } => solved.point(b).unwrap() - solved.point(a).unwrap(),
            ref other => panic!("expected a line, got {other:?}"),
        };
        assert!(direction(handle).dot(direction(reference)).abs() < 1e-7);

        let angle_reference = ids(&run(&mut s, "sketch.line", json!({"points": [[50, 0], [50, 20]]}))["curves"])[0].clone();
        run(&mut s, "sketch.dimension", json!({"entities": [angle_handle_id, angle_reference], "type": "angle", "value": "90 deg"}));
        let sketch = sketch(&s);
        assert!(
            sketch
                .constraints
                .iter()
                .any(|constraint| { matches!(constraint.kind, solidcraft_sketch::ConstraintKind::Angle { .. }) && constraint.param.is_some() })
        );
    }

    fn factorial(n: usize) -> f64 {
        (1..=n).fold(1.0, |a, b| a * b as f64)
    }

    /// The derivatives 1…`order` of exact piece `seg` at its end (`at_end`), from the piece's own
    /// geometry: what a blend must match, computed here independently of `Seg2Geom::derivatives`.
    fn piece_derivatives(seg: &Seg2, at_end: bool, order: usize) -> Vec<Vec2> {
        let t = if at_end { 1.0 } else { 0.0 };
        let p = seg.point_at(t);
        let mut d = match *seg {
            Seg2::Line { a, b } => vec![b - a, Vec2::ZERO, Vec2::ZERO, Vec2::ZERO],
            Seg2::Arc { center, sweep, .. } => {
                let (v, s2) = (seg.derivative(t), sweep * sweep);
                vec![v, (p - center) * -s2, v * -s2, (p - center) * (s2 * s2)]
            }
            Seg2::Cubic { p0, p1, p2, p3 } => {
                let third = (p3 - p2 * 3.0 + p1 * 3.0 - p0) * 6.0;
                if at_end {
                    vec![(p3 - p2) * 3.0, (p3 - p2 * 2.0 + p1) * 6.0, third, Vec2::ZERO]
                } else {
                    vec![(p1 - p0) * 3.0, (p0 - p1 * 2.0 + p2) * 6.0, third, Vec2::ZERO]
                }
            }
            Seg2::Conic { a, apex, b, w } => {
                // The rational quadratic's numerator N and weight D as quadratics in the power
                // basis; dividing N's series by D's (constant term 1 at both ends) has to give the
                // Taylor coefficients of the curve.
                let (n0, n1, n2) = (a, apex * (2.0 * w) - a * 2.0, a - apex * (2.0 * w) + b);
                let (e1, e2) = (2.0 * (w - 1.0), 2.0 * (1.0 - w));
                let h = 1e-3;
                let series = |f: &dyn Fn(f64) -> Vec2| [f(t), (f(t + h) - f(t - h)) / (2.0 * h), (f(t + h) - f(t) * 2.0 + f(t - h)) / (2.0 * h * h)];
                let n = series(&|x| n0 + n1 * x + n2 * (x * x));
                let den = [1.0 + e1 * t + e2 * (t * t), e1 + e2 * (2.0 * t), e2];
                let mut x = vec![n[0] / den[0]];
                for j in 1..=order {
                    let mut v = n.get(j).copied().unwrap_or(Vec2::ZERO);
                    for i in 1..=j {
                        v -= x[j - i] * den.get(i).copied().unwrap_or(0.0);
                    }
                    x.push(v / den[0]);
                }
                x.remove(0);
                x.into_iter().enumerate().map(|(i, v)| v * factorial(i + 1)).collect()
            }
            Seg2::Bezier { .. } => panic!("a test piece is not a high-degree Bézier"),
        };
        d.truncate(order);
        d
    }

    /// The derivatives 1…`order` the blend's own control polygon carries at an end: the j-th
    /// difference of the controls, scaled by `n!/(n − j)!` (the Bézier endpoint identity).
    fn blend_derivatives(ctrl: &[Vec2], at_end: bool, order: usize) -> Vec<Vec2> {
        let c: Vec<Vec2> = if at_end { ctrl.iter().rev().copied().collect() } else { ctrl.to_vec() };
        let n = c.len() - 1;
        let (mut diffs, mut scale) = (c, 1.0);
        let mut out = Vec::new();
        for j in 1..=order {
            diffs = diffs.windows(2).map(|w| w[1] - w[0]).collect();
            scale *= (n + 1 - j) as f64;
            out.push(diffs.first().copied().unwrap_or_default() * scale);
        }
        if at_end {
            for (i, v) in out.iter_mut().enumerate() {
                if i % 2 == 0 {
                    *v = -*v;
                }
            }
        }
        out
    }

    /// The blend curve's control points, its degree and the one exact piece they make.
    fn blend_of(s: &Session, id: &str) -> (Vec<Vec2>, usize, Seg2) {
        let sk = sketch(s);
        let ci = sk.curve_index(id).unwrap();
        let ctrl: Vec<Vec2> = sk.curves[ci].kind.point_ids().iter().map(|i| sk.point(*i).unwrap()).collect();
        let degree = match sk.curves[ci].kind {
            CurveKind::Spline { degree, .. } => usize::from(degree),
            ref other => panic!("{other:?}"),
        };
        let pieces = sk.exact_pieces(ci);
        assert_eq!(pieces.len(), 1, "{pieces:?}");
        (ctrl, degree, pieces[0])
    }

    /// The reference pair the tests build: a line `(0, 0)`–`(6, 0)` ending at `a` and a three-point
    /// control spline starting at `b`, so the blend runs out of the first and into the second with
    /// no reversal at either joint.
    fn two_references(s: &mut Session) -> (String, String, [Vec2; 4]) {
        let a = ids(&run(s, "sketch.line", json!({"points": [[0, 0], [6, 0]]}))["curves"])[0].clone();
        let bctrl = [Vec2::new(20.0, 10.0), Vec2::new(24.0, 14.0), Vec2::new(30.0, 9.0), Vec2::new(34.0, 6.0)];
        let b = ids(&run(s, "sketch.spline.control_point", json!({"points": [[20, 10], [24, 14], [30, 9], [34, 6]]}))["curves"])[0].clone();
        (a, b, bctrl)
    }

    #[test]
    fn blend_curve_matches_both_references_through_the_requested_order() {
        for order in 1..=4usize {
            let mut s = new_sketch();
            let (a, b, bctrl) = two_references(&mut s);
            let r = run(
                &mut s,
                "sketch.blend_curve",
                json!({
                    "a": format!("{a}.end"),
                    "b": format!("{b}.start"),
                    "continuity": format!("g{order}"),
                }),
            );
            let sp = ids(&r["curves"])[0].clone();
            let (ctrl, degree, piece) = blend_of(&s, &sp);
            assert_eq!(degree, 2 * order + 1, "g{order} is one Bézier of degree 2k+1");
            assert_eq!(ctrl.len(), 2 * order + 2, "g{order} control count");
            assert!(r["sketch"]["solved"].as_bool().unwrap_or(false), "{r}");
            assert!(piece.start().dist(Vec2::new(6.0, 0.0)) < 1e-12 && piece.end().dist(bctrl[0]) < 1e-12, "the blend joins `a` and `b`");

            // What each reference supplies at the joint: the line's own derivative at its end (and
            // nothing higher) and the cubic's at its start.
            let line = piece_derivatives(&Seg2::Line { a: Vec2::ZERO, b: Vec2::new(6.0, 0.0) }, true, 4);
            let cubic = piece_derivatives(&Seg2::Cubic { p0: bctrl[0], p1: bctrl[1], p2: bctrl[2], p3: bctrl[3] }, false, 4);
            let got0 = blend_derivatives(&ctrl, false, 4);
            let got1 = blend_derivatives(&ctrl, true, 4);
            // g1 is the tangent construction of the tool: the first derivative is parallel to the
            // reference's (that is what G1 is), with the tool's own chord-scaled magnitude. g2 and
            // up match the reference's derivative vectors themselves.
            let tan_line = line[0].normalized().unwrap();
            let tan_cubic = cubic[0].normalized().unwrap();
            assert!(got0[0].cross(tan_line).abs() < 1e-9 && got0[0].dot(tan_line) > 0.0, "g{order} leaves `a` along {tan_line:?}, not {:?}", got0[0]);
            assert!(
                got1[0].cross(tan_cubic).abs() < 1e-9 && got1[0].dot(tan_cubic) > 0.0,
                "g{order} enters `b` along {tan_cubic:?}, not {:?}",
                got1[0]
            );
            for j in 1..order {
                assert!(got0[j].dist(line[j]) < 1e-9, "g{order} at a, order {}: {:?} vs {:?}", j + 1, got0[j], line[j]);
                assert!(got1[j].dist(cubic[j]) < 1e-9, "g{order} at b, order {}: {:?} vs {:?}", j + 1, got1[j], cubic[j]);
            }
            if order >= 2 {
                for (got, want) in [(got0[0], line[0]), (got1[0], cubic[0])] {
                    assert!(got.dist(want) < 1e-9, "g{order} matches the reference's own derivative: {got:?} vs {want:?}");
                }
            }
            // The next order up is not met: the line has no derivative there at all, while a blend of
            // degree 2k+1 has.
            if order < 4 {
                let next = got0[order];
                assert!(next.dist(line[order]) > 1e-6, "g{order} matched one order too many at a: {next:?}");
            }
            // Curvature itself (orientation-free, from finite differences of the samples) agrees at
            // both joints once the order asks for it.
            if order >= 2 {
                let curve = |x: f64| piece.point_at(x.clamp(0.0, 1.0));
                let line_f = |x: f64| Vec2::new(6.0 * x, 0.0);
                let cubic_f = |x: f64| Seg2::Cubic { p0: bctrl[0], p1: bctrl[1], p2: bctrl[2], p3: bctrl[3] }.point_at(x);
                let k0 = solidcraft_sketch::end_curvature(&curve, false);
                let ka = solidcraft_sketch::end_curvature(&line_f, true);
                let k1 = solidcraft_sketch::end_curvature(&curve, true);
                let kb = solidcraft_sketch::end_curvature(&cubic_f, false);
                assert!(k0.dist(ka) < 1e-3, "g{order} curvature at a: {k0:?} vs {ka:?}");
                assert!(k1.dist(kb) < 1e-3, "g{order} curvature at b: {k1:?} vs {kb:?}");
            }
        }
    }

    #[test]
    fn blend_curve_g1_is_the_tangent_construction_with_its_constraints() {
        let mut s = new_sketch();
        let (a, b, bctrl) = two_references(&mut s);
        let r = run(&mut s, "sketch.blend_curve", json!({"a": format!("{a}.end"), "b": format!("{b}.start")}));
        let sp = ids(&r["curves"])[0].clone();
        let (ctrl, degree, _) = blend_of(&s, &sp);
        assert_eq!(degree, 3, "the default is the cubic tangent spline");
        let (qa, qb) = (Vec2::new(6.0, 0.0), bctrl[0]);
        let l = qa.dist(qb);
        let tb = (qb - bctrl[1]).normalized().unwrap();
        let want = [qa, qa + Vec2::X * (l / 3.0), qb + tb * (l / 3.0), qb];
        for (i, q) in want.iter().enumerate() {
            assert!(ctrl[i].dist(*q) < 1e-9, "g1 control {i}: {:?} vs {q:?}", ctrl[i]);
        }
        assert_eq!(ids(&r["constraints"]).len(), 2, "the two tangents are kept: {r}");
        // g2…g4 meet the derivatives by construction and need no constraint of their own.
        for order in 2..=4usize {
            let mut s = new_sketch();
            let (a, b, _) = two_references(&mut s);
            let r = run(
                &mut s,
                "sketch.blend_curve",
                json!({
                    "a": format!("{a}.end"),
                    "b": format!("{b}.start"),
                    "continuity": format!("g{order}"),
                }),
            );
            assert!(ids(&r["constraints"]).is_empty(), "g{order}: {r}");
        }
    }

    #[test]
    fn blend_curve_between_two_lines_is_curvature_free_to_the_requested_order() {
        // Two lines meeting at a right angle: from G2 on, the blend has the lines' own zero
        // curvature at both joints (a corner with no curvature jump).
        for order in 2..=4usize {
            let mut s = new_sketch();
            let a = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [2, 0]]}))["curves"])[0].clone();
            let b = ids(&run(&mut s, "sketch.line", json!({"points": [[20, 10], [20, 12]]}))["curves"])[0].clone();
            let r = run(
                &mut s,
                "sketch.blend_curve",
                json!({
                    "a": format!("{a}.end"),
                    "b": format!("{b}.start"),
                    "continuity": format!("g{order}"),
                }),
            );
            let sp = ids(&r["curves"])[0].clone();
            let (ctrl, degree, piece) = blend_of(&s, &sp);
            assert_eq!(degree, 2 * order + 1);
            let got0 = blend_derivatives(&ctrl, false, 4);
            let got1 = blend_derivatives(&ctrl, true, 4);
            assert!(got0[0].dist(Vec2::new(2.0, 0.0)) < 1e-12, "g{order} leaves `a` along +x: {:?}", got0[0]);
            assert!(got1[0].dist(Vec2::new(0.0, 2.0)) < 1e-12, "g{order} enters `b` along +y: {:?}", got1[0]);
            for j in 1..order {
                assert!(got0[j].len() < 1e-12, "g{order}: a line has no order-{} derivative", j + 1);
                assert!(got1[j].len() < 1e-12, "g{order}: a line has no order-{} derivative", j + 1);
            }
            if order < 4 {
                assert!(got0[order].len() > 1e-6, "g{order}: the blend curves, the line does not");
            }
            assert!(piece.start().dist(Vec2::new(2.0, 0.0)) < 1e-12 && piece.end().dist(Vec2::new(20.0, 10.0)) < 1e-12);
        }
    }

    #[test]
    fn blend_curve_matches_a_conic_reference() {
        for order in 2..=4usize {
            let mut s = new_sketch();
            let a = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [2, 0]]}))["curves"])[0].clone();
            let b = ids(&run(&mut s, "sketch.conic", json!({"start": [20, 10], "apex": [26, 16], "end": [30, 10], "rho": 0.7}))["curves"])[0].clone();
            let r = run(
                &mut s,
                "sketch.blend_curve",
                json!({
                    "a": format!("{a}.end"),
                    "b": format!("{b}.start"),
                    "continuity": format!("g{order}"),
                }),
            );
            let sp = ids(&r["curves"])[0].clone();
            let (ctrl, degree, _) = blend_of(&s, &sp);
            assert_eq!(degree, 2 * order + 1);
            // The conic's own derivatives at its start: `w` comes from the sketch's `rho`, and the
            // series division in `piece_derivatives` is the expectation.
            let w = 0.7 / (1.0 - 0.7);
            let conic = Seg2::Conic { a: Vec2::new(20.0, 10.0), apex: Vec2::new(26.0, 16.0), b: Vec2::new(30.0, 10.0), w };
            let want = piece_derivatives(&conic, false, order);
            let got = blend_derivatives(&ctrl, true, order);
            for j in 0..order {
                assert!(got[j].dist(want[j]) < 1e-8 * want[j].len().max(1.0), "g{order} order {}: {:?} vs {:?}", j + 1, got[j], want[j]);
            }
        }
    }

    /// #28151: the end of a construction line is an end to blend to, on either side and on
    /// both, at G1 and G2; the blend itself is normal geometry. Where a normal line shares the
    /// end with a construction line, the blend still follows the normal one.
    #[test]
    fn blend_curve_takes_the_ends_of_construction_lines() {
        for (first, second) in [(false, true), (true, false), (true, true)] {
            for continuity in ["g1", "g2"] {
                let mut s = new_sketch();
                let a = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "construction": first}))["curves"])[0].clone();
                let b = ids(&run(&mut s, "sketch.line", json!({"points": [[20, 5], [30, 5]], "construction": second}))["curves"])[0].clone();
                let r = run(&mut s, "sketch.blend_curve", json!({"a": format!("{a}.end"), "b": format!("{b}.start"), "continuity": continuity}));
                let sp = ids(&r["curves"])[0].clone();
                let (ctrl, _, _) = blend_of(&s, &sp);
                let (start, end) = (blend_derivatives(&ctrl, false, 1)[0], blend_derivatives(&ctrl, true, 1)[0]);
                assert!(start.y.abs() < 1e-9 && start.x > 0.0, "{first} {second} {continuity}: leaves along the first line, {start:?}");
                assert!(end.y.abs() < 1e-9 && end.x != 0.0, "{first} {second} {continuity}: meets the second line along it, {end:?}");
                let sk = sketch(&s);
                assert!(!sk.curves[sk.curve_index(&sp).unwrap()].construction, "the blend is normal geometry");
            }
        }
        let mut s = new_sketch();
        let c = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "construction": true}))["curves"])[0].clone();
        run(&mut s, "sketch.line", json!({"points": [format!("{c}.end"), [10, 10]]}));
        let b = ids(&run(&mut s, "sketch.line", json!({"points": [[30, 20], [40, 20]]}))["curves"])[0].clone();
        let r = run(&mut s, "sketch.blend_curve", json!({"a": format!("{c}.end"), "b": format!("{b}.start")}));
        let (ctrl, _, _) = blend_of(&s, &ids(&r["curves"])[0]);
        let start = blend_derivatives(&ctrl, false, 1)[0];
        assert!(start.x.abs() < 1e-9 && start.y != 0.0, "the normal line at the shared end gives the tangent, {start:?}");
    }

    /// #29333: `construction: true` makes the blend construction geometry, at every continuity
    /// and whatever the two lines are.
    #[test]
    fn blend_curve_with_construction_is_construction_geometry() {
        for (first, second) in [(false, false), (false, true), (true, false), (true, true)] {
            for continuity in ["g1", "g2"] {
                let mut s = new_sketch();
                let a = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "construction": first}))["curves"])[0].clone();
                let b = ids(&run(&mut s, "sketch.line", json!({"points": [[20, 5], [30, 5]], "construction": second}))["curves"])[0].clone();
                let r = run(
                    &mut s,
                    "sketch.blend_curve",
                    json!({"a": format!("{a}.end"), "b": format!("{b}.start"), "continuity": continuity, "construction": true}),
                );
                let sp = ids(&r["curves"])[0].clone();
                let sk = sketch(&s);
                assert!(sk.curves[sk.curve_index(&sp).unwrap()].construction, "{first} {second} {continuity}: {r}");
            }
        }
    }

    #[test]
    fn a_conic_whose_start_end_and_apex_are_one_place_is_refused() {
        let mut s = new_sketch();
        let count = |s: &Session| {
            let sk = s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.clone();
            (sk.curves.len(), sk.points.len())
        };
        let empty = count(&s);
        // Coordinates make a new point each time, so the same place given twice is two points.
        for (start, end, apex) in [([0, 0], [0, 0], [5, 5]), ([0, 0], [10, 0], [0, 0]), ([0, 0], [10, 0], [10, 0])] {
            let e = s.execute("sketch.conic", &json!({"start": start, "end": end, "apex": apex})).unwrap_err().to_string();
            assert!(e.contains("start, end and apex must differ"), "{start:?} {end:?} {apex:?}: {e}");
            assert_eq!(count(&s), empty, "a refused conic leaves nothing behind");
        }
        // Places that are only close are still three places.
        run(&mut s, "sketch.conic", json!({"start": [0, 0], "end": [10, 0], "apex": [5, 5]}));
        run(&mut s, "sketch.conic", json!({"start": [20, 0], "end": [20.001, 0], "apex": [20, 0.001]}));
        assert_eq!(count(&s).0, empty.0 + 2);
    }

    #[test]
    fn blend_curve_refuses_hostile_orders_and_degenerate_references() {
        let mut s = new_sketch();
        let (a, b, _) = two_references(&mut s);
        let ends = json!({"a": format!("{a}.end"), "b": format!("{b}.start")});
        for (order, want) in [("g0", true), ("g9", true), ("G9", true), ("curvature", true), ("", false), ("g2", false), ("G4", false)] {
            let mut p = ends.clone();
            p["continuity"] = json!(order);
            let r = s.execute("sketch.blend_curve", &p);
            assert_eq!(r.is_err(), want, "continuity {order:?}: {r:?}");
            assert!(r.is_ok() || r.unwrap_err().to_string().contains("continuity"), "continuity {order:?} needs a clear error");
        }
        let mut numbered = ends.clone();
        numbered["continuity"] = json!(3);
        assert!(s.execute("sketch.blend_curve", &numbered).is_err(), "a number is not a continuity");
        // A point that is not an end of a curve, and the same end twice.
        let p = ids(&run(&mut s, "sketch.point", json!({"point": [50, 50]}))["created"]["points"])[0].clone();
        let e = s.execute("sketch.blend_curve", &json!({"a": p, "b": format!("{b}.start")})).unwrap_err().to_string();
        assert!(e.contains("no curve ends at `a`"), "{e}");
        let e = s.execute("sketch.blend_curve", &json!({"a": format!("{a}.end"), "b": format!("{a}.end")})).unwrap_err().to_string();
        assert!(e.contains("ends must differ"), "{e}");
        // The helper behind the command refuses a corrupt (non-finite) reference and a reference
        // with no tangent at all, never guessing at them.
        let mut broken = solidcraft_sketch::Sketch::new();
        let p0 = broken.add_point(Vec2::new(1.0, 1.0), None).unwrap();
        let p1 = broken.add_point(Vec2::ZERO, None).unwrap();
        let l = broken
            .add_curve(CurveKind::Spline { pts: vec![p1, p0], control: true, degree: 1, periodic: false, nurbs: None, handles: Vec::new() }, None)
            .unwrap();
        broken.points[p0].pos = Vec2::new(f64::NAN, 4.0);
        assert!(super::joint_derivatives(&broken, l, p1, 2, true, "a", "sketch.blend_curve").is_err(), "non-finite geometry");
        let mut flat = solidcraft_sketch::Sketch::new();
        let q0 = flat.add_point(Vec2::new(3.0, 3.0), None).unwrap();
        let q1 = flat.add_point(Vec2::new(3.0, 3.0), None).unwrap();
        let d = flat
            .add_curve(CurveKind::Spline { pts: vec![q0, q1], control: true, degree: 1, periodic: false, nurbs: None, handles: Vec::new() }, None)
            .unwrap();
        let e = super::joint_derivatives(&flat, d, q0, 2, true, "a", "sketch.blend_curve").unwrap_err().to_string();
        assert!(e.contains("no tangent"), "{e}");
        assert!(solidcraft_geom::hermite_bezier(Vec2::ZERO, Vec2::X, &[Vec2::Y; 5], &[Vec2::Y; 5]).is_none(), "no order above g4");
    }

    #[test]
    fn blend_curve_with_g4_closes_a_profile_that_measures_exactly() {
        // A quarter-turn blend from (2, 0) into a line at (20, 10), closed by the chord between its
        // ends: the region's area comes from the degree-9 curve, not from its chord.
        let mut s = new_sketch();
        let a = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [2, 0]]}))["curves"])[0].clone();
        let b = ids(&run(&mut s, "sketch.line", json!({"points": [[20, 10], [20, 12]]}))["curves"])[0].clone();
        let r = run(
            &mut s,
            "sketch.blend_curve",
            json!({
                "a": format!("{a}.end"),
                "b": format!("{b}.start"),
                "continuity": "g4",
            }),
        );
        let sp = ids(&r["curves"])[0].clone();
        let (ctrl, degree, piece) = blend_of(&s, &sp);
        assert_eq!(degree, 9, "G4 is one degree-9 Bézier");
        assert_eq!(ctrl.len(), 10);
        // The command still reports what it added, with stable ids: ten controls of which the two
        // joints are the references' own points, so eight new points, and no new constraint.
        assert_eq!(ids(&r["created"]["curves"]), vec![sp.clone()], "{r}");
        assert_eq!(ids(&r["created"]["points"]).len(), 8, "{r}");
        assert!(ids(&r["created"]["constraints"]).is_empty() && ids(&r["created"]["dimensions"]).is_empty(), "{r}");
        run(&mut s, "sketch.line", json!({"points": [[20, 10], [2, 0]], "ids": "chord"}));
        // Drop the two references: what is left is the blend and its chord, one closed region.
        run(&mut s, "sketch.delete", json!({"entities": [a, b]}));
        let id = s.active_sketch.unwrap();
        let state = s.model.state();
        let profiles = &state.sketch(id).unwrap().profiles;
        assert_eq!(profiles.len(), 1, "the blend and the chord close one region");
        let area = profiles[0].area;
        // A fine sampling of the exact piece plus the straight chord reproduces the area; the chord
        // alone (what a polyline approximation would give) is exactly zero.
        let n = 20_000;
        let mut sampled = 0.0;
        for i in 0..n {
            let (t0, t1) = (i as f64 / n as f64, (i + 1) as f64 / n as f64);
            sampled += 0.5 * piece.point_at(t0).cross(piece.point_at(t1));
        }
        // The chord back from (20, 10) to (2, 0) contributes its own shoelace term; together they
        // are the region.
        sampled += 0.5 * Vec2::new(20.0, 10.0).cross(Vec2::new(2.0, 0.0));
        assert!((area - sampled.abs()).abs() < 1e-4, "{area} vs {sampled}");
        assert!(area > 1e-2, "the blend curves away from the chord: {area}");
        // And the degree-9 profile still extrudes to its area times the height (the kernel's
        // volume of a free-form body is a numerical integration, so this is the same 2e-4 the
        // neighbouring free-form extrusion test allows).
        run(&mut s, "solid.extrude", json!({"distance": 5}));
        let m = run(&mut s, "inspect.measure", json!({}));
        let volume = m["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN);
        assert!((volume - area * 5.0).abs() / (area * 5.0) < 2e-4, "volume {volume} vs {}", area * 5.0);
        assert!(m["bodies"][0]["faces"].as_u64().unwrap_or(0) >= 3, "a solid with the blend as a side: {m}");
    }
}

#[cfg(test)]
mod text_color_tests {
    use serde_json::json;
    use solidcraft_sketch::LinkSource;

    use crate::Session;

    fn run(s: &mut Session, id: &str, p: serde_json::Value) -> serde_json::Value {
        match s.execute(id, &p) {
            Ok(v) => v,
            Err(e) => panic!("{id} {p}: {e}"),
        }
    }

    #[test]
    fn text_creation_stores_custom_rgb_color() {
        let mut s = Session::default();

        run(&mut s, "sketch.create", json!({"plane": "XY"}));

        let result = run(
            &mut s,
            "sketch.text",
            json!({
                "text": "SolidCraft",
                "at": [0, 0],
                "color": [255, 0, 0]
            }),
        );

        let link = result["link"].as_str().expect("text link").to_string();

        let sketch_id = s.active_sketch.unwrap();
        let state = s.model.state();
        let sketch = state.sketch(sketch_id).unwrap();

        let source = &sketch.sketch.link(&link).expect("text source").source;

        match source {
            LinkSource::Text { color, .. } => {
                assert_eq!(*color, Some([255, 0, 0]));
            }
            _ => panic!("expected a text source"),
        }
    }

    #[test]
    fn text_edit_preserves_custom_color_when_omitted() {
        let mut s = Session::default();

        run(&mut s, "sketch.create", json!({"plane": "XY"}));

        let result = run(
            &mut s,
            "sketch.text",
            json!({
                "text": "SolidCraft",
                "at": [0, 0],
                "color": [255, 0, 0]
            }),
        );

        let link = result["link"].as_str().unwrap().to_string();

        run(
            &mut s,
            "sketch.edit_text",
            json!({
                "link": link,
                "text": "SolidCraft 2"
            }),
        );

        let sketch_id = s.active_sketch.unwrap();
        // The design holds the colour: the model's solved copy may have an older one.
        let source = &s.doc.sketch(sketch_id).unwrap().link(&link).unwrap().source;

        match source {
            LinkSource::Text { color, .. } => {
                assert_eq!(*color, Some([255, 0, 0]));
            }
            _ => panic!("expected a text source"),
        }
    }

    #[test]
    fn text_edit_clears_custom_color_with_null() {
        let mut s = Session::default();

        run(&mut s, "sketch.create", json!({"plane": "XY"}));

        let result = run(
            &mut s,
            "sketch.text",
            json!({
                "text": "SolidCraft",
                "at": [0, 0],
                "color": [255, 0, 0]
            }),
        );

        let link = result["link"].as_str().unwrap().to_string();

        run(
            &mut s,
            "sketch.edit_text",
            json!({
                "link": link,
                "color": null
            }),
        );

        let sketch_id = s.active_sketch.unwrap();
        // The design holds the colour: the model's solved copy may have an older one.
        let source = &s.doc.sketch(sketch_id).unwrap().link(&link).unwrap().source;

        match source {
            LinkSource::Text { color, .. } => {
                assert_eq!(*color, None);
            }
            _ => panic!("expected a text source"),
        }
    }

    #[test]
    fn text_custom_color_survives_save_and_reopen() {
        let mut s = Session::default();

        run(&mut s, "sketch.create", json!({"plane": "XY"}));

        let result = run(
            &mut s,
            "sketch.text",
            json!({
                "text": "SolidCraft",
                "at": [0, 0],
                "color": [255, 0, 0]
            }),
        );

        let link = result["link"].as_str().unwrap().to_string();
        let sketch_id = s.active_sketch.unwrap();

        let saved = s.doc.to_json();
        let reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());

        let state = reopened.model.state();
        let sketch = state.sketch(sketch_id).unwrap();
        let source = &sketch.sketch.link(&link).unwrap().source;

        match source {
            LinkSource::Text { color, .. } => {
                assert_eq!(*color, Some([255, 0, 0]));
            }
            _ => panic!("expected a text source"),
        }
    }

    #[test]
    fn text_creation_rejects_invalid_rgb_values() {
        for color in [json!([256, 0, 0]), json!([-1, 0, 0]), json!([1, 2])] {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XY"}));

            let result = s.execute(
                "sketch.text",
                &json!({
                    "text": "SolidCraft",
                    "at": [0, 0],
                    "color": color
                }),
            );

            assert!(result.is_err(), "Invalid color was accepted");
        }
    }
}
