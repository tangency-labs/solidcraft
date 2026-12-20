//! `drawing.dimension.add`, `.edit`, `.repair` and `.inspect` (W19d, #4896; B5, #4892): a dimension
//! on a saved view of the open drawing, its settings, a new name for a reference it lost, and what
//! it reads now. What a dimension measures is picked (a point, or an edge's index) and saved by
//! name, never by the point picked ([`solidcraft_doc::Document::edge_reference`]); its value comes
//! from the model each time it is read ([`solidcraft_doc::Document::resolve_dimensions`]). Adding,
//! editing and repairing are one undo step of the drawing each, and none of the commands evaluates
//! the model.

use std::sync::Arc;

use cad_values::{Vec2, Vec3};
use serde_json::{Value, json};
use solidcraft_doc::display_units::unit_scale;
use solidcraft_doc::drawing::centre_line::ENDS;
use solidcraft_doc::drawing::dimension::{
    AngleArm, AngleLine, Candidate, CentreEnd, CornerPick, DEFAULT_DECIMALS, Dimension, DimensionKind, DimensionRole, DimensionTolerance, EdgePick,
    LinePick, ModelEdge, ModelFace, ModelPoint, Reference, Resolved, RoundFace, SeenCylinder, SetKind, Silhouette, Status, TextPlace,
    check_centre_angle, check_centres, check_chain_length, check_set_targets,
};
use solidcraft_doc::drawing::flat_ref::{FlatFeatures, FlatKind, FlatRef};
use solidcraft_doc::drawing::length_format::LengthFormat;
use solidcraft_doc::drawing::line_maths::LineCoords;
use solidcraft_doc::drawing::measure::{LinearDirection, Reading, SilhouetteSide};
use solidcraft_doc::drawing::{ByNumber, Drawing, kept_by_number};
use solidcraft_doc::ids;
use solidcraft_geom::Aabb2;
use solidcraft_geom::prelude::*;

use solidcraft_geom::paper::Scene;
use solidcraft_geom::paper::annotate::EndStyle;
use solidcraft_sketch::PaperFonts;

use super::CommandSpec;
use super::drawing_view::{check_drawn, drawn_warning};
use crate::drawing_dimension_paper::{Drag, LineRole, NotDragged, SET_STEP_MM, TextDirection, dragged, paper_group};
use crate::drawing_scene::{NO_PLACE, moved};
use crate::drawing_view::Room;
use crate::params::bad;
use crate::schema::drawing_dimension::{
    AddParams, AngleLineParam, ArmParam, ArrowResult, BendParam, CandidateResult, CentreEndParam, CentrePickParam, CornerParam,
    DimensionLayoutResult, DimensionResult, DimensionSet, EdgeParam, EditParams, EditResult, FaceParam, FlatPlaceParam, InspectParams, KindParam,
    MemberResult, OverallAxis, PickParam, RepairParams, SetPointParam, SilhouetteParam, SlotParam, ToleranceParam,
};
use crate::schema::sketch_dimension::RoleParam;
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const ADD: &str = "drawing.dimension.add";
const ADD_CONTRACT: TypedContract<AddParams> = TypedContract::new();
const EDIT: &str = "drawing.dimension.edit";
const EDIT_CONTRACT: TypedContract<EditParams> = TypedContract::new();
const INSPECT: &str = "drawing.dimension.inspect";
const INSPECT_CONTRACT: TypedContract<InspectParams> = TypedContract::new();
const REPAIR: &str = "drawing.dimension.repair";
const REPAIR_CONTRACT: TypedContract<RepairParams> = TypedContract::new();

/// How far a new dimension's line is from what it measures, on paper, until a dimension style
/// gives it (D1). A new linear, length or chain dimension takes its side ([`side_by_default`]).
const DEFAULT_OFFSET_MM: f64 = 10.0;
/// How far beside a line's middle, on paper, [`side_by_default`] looks for material.
const LOOK_PAST_MM: f64 = 0.5;
/// How near the middle of a view's model box, in model mm, a line's middle is on it.
const ON_CENTRE_MM: f64 = 1e-6;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(ADD, "Add Drawing Dimension", crate::checked!("drawing.dimension.add", add)).begins_edit()
        .icon("dimension")
        .in_drawing()
        .doc_only()
        .contract(&ADD_CONTRACT)
        .output(output_schema_for::<DimensionResult>)
        .params(
            "view: a saved view's id; kind: {linear: {a, b: corners, direction?: aligned (default), horizontal, vertical or {along: [x, y]}, \
             reading?: projected (default) or true}}, {length: {edge, direction?, reading?}}, {angle: {a, b: lines, each an edge \
             (straight, or round and seen edge-on; also as {edge: an edge}) or {axis: a cylinder or cone face} for its axis; reading?, other_side?}}, \
             {radial: {edge: a circle or an arc the view sees face on, diameter?: by default for a whole circle or \
             half a turn or more}}, {pitch: {circle: a pitch circle's id on the same view, diameter?: true (default, its PCD) or false: \
             it follows the holes, is lost while the circle is deleted, and its text starts as the drawing's pitch_text}}, \
             {centres: {a, b: each {mark: a centre mark's id}, {line_end: {line: a centre line's id, end: a or b}}, {line: a centre \
             line's id}, {circle: a pitch circle's id} (its centre), {point: a corner} or {edge: a straight edge}, the centre ones on \
             the same view; direction?, reading?: as a linear one's: between points as a linear one, square to a line (aligned and \
             projected only), between two parallel lines; it follows the model through them and is lost while one is deleted}}, \
             {centre_angle: {a, b: each {line: a centre line's id}, {edge: a straight edge} or {radius: {circle: a pitch circle's id, \
             hole: its hole's number from 0}}, reading?, other_side?: as an angle's: between lines as an angle, between two radii of \
             one pitch circle the angle at its centre from one hole to the other (no other_side)}}, {cylinder: {face: a face of a whole cylinder the view doesn't see end-on, read as Ø between its \
             silhouettes}}, {sphere: {face: a face of a sphere, read as SØ when the body's faces on it are the whole sphere, else as SR \
             on the arc of its outline in the view that is on them}}, {cone: {face: a face of a cone whose two silhouettes in the view \
             are on it, read as its included angle, foreshortened unless the view's plane holds its axis}}, {torus: {face: a face of a torus, \
             the round of a round part's edge, on a view square to its axis: read as R, the tube's radius, on the arc of its outline that is on it}}, {silhouettes: {a, b: {face, side: near or far, the silhouette nearer the other cylinder or farther}, \
             direction?: as a linear one's, aligned being square to them}: two of one cylinder make its cylinder dimension}, \
             {faces: {a, b: flat, parallel faces the view sees edge-on, or an outside cylinder or sphere, read at its tangent square to the direction, \
             direction?: as a linear one's, aligned being square to a flat one (two curved faces take a direction)}}, \
             {overall: {body: a body's name, path?, direction?: horizontal (its width, default) or vertical (its height): its size in the view with rounded corners included, \
             between the two flat faces that bound it, or to the tangent of a cylinder or sphere where it bounds the body, saved as a faces dimension. \
             A body bounded on both sides by one whole cylinder or circle takes its diameter (a cylinder or radial diameter dimension). \
             Where a corner is the body's extreme on each side instead, as a mitred or slanted end's is, it is measured between those corners (a linear dimension).}} or \
             {chain: {points: [3 to 64 corners, in order along one line], direction?: as a linear one's, aligned being first to \
             last}} or {baseline: {origin: a corner, targets: [2 to 64 corners, in any order], direction?: as a linear one's, aligned \
             being from the origin to the last target, the others running toward the target farthest from it}: a dimension from the origin to each target, stacked 7 mm apart on paper, the \
             nearest first; a target before the origin along the line, or in line with it, can't be measured} or {ordinate: as a \
             baseline's, with 1 to 64 targets: each target's distance at the end of a leader from it, the origin's as 0, numbers that \
             would overlap moved apart; a horizontal line runs right and a vertical one up, an aligned line or one along a direction runs from the origin \
             toward the last target, and a target before the origin reads negative}; a chain's point or a set's origin or target may also be a centre annotation of the view, \
             {mark}, {line_end: {line, end: a or b}} or {circle}, by its id, as a centres end; on a flat pattern view, which draws no model edges, its body's flat (#19754): \
             {flat_distance: {a, b: places, direction?: as a linear one's, aligned being square to a line}: a corner or a hole's centre to another, a point to a line square to it, \
             or across two parallel lines (an edge and a bend line, two opposite edges)}, {flat_length: {line: an edge or a bend, direction?}} or {flat_radial: {hole, diameter?: \
             true (default) or false for its radius}}, a place being {edge: [x, y]}, {bend: [x, y] or its number in the bend table}, {corner: [x, y]} or {hole: [x, y]} in the flat's own mm \
             (sheet.flat_pattern's, before the view's turn; drawing.scene.line's flat names one), the nearest of its kind: saved by where it lies and which way it faces, found again \
             as the nearest of its kind facing that way within 5 sheet thicknesses of where it was (an edge or a corner that is the only one facing its way however far it moved), lost when there is none, ambiguous when two are as near or none of several is in reach; an edge is a point on it [x, y, z] in the design's frame, {point} or {body, index}, and a \
             corner a point, {point}, {edges: [2 to 16 edges, or one: its end that no other edge reaches, as a dome's tip on its axis]}, {centre: an edge that is a circle or an arc} or {intersection: {a, b}} (the virtual sharp where two lines meet, each {edge} or {axis: a cylinder or cone face}, with its own path?), and a face a point on \
             it, {point} or {body, index}, each with path?: the \
             occurrences its body is placed through, from the top; offset_mm?: the dimension line's distance on paper, signed, on the view's own axes: a linear, length, chain or set one's line is above or left of what it measures when positive, below or right when negative, and a turned view turns those sides with it (default 10; a linear, length, chain or set one's on the side away from what it measures; a single linear, radial or overall dimension, chain or baseline uses the other side if only that side fits in the drawing space; a chain or baseline can also move closer if both sides cross the border; an ordinate set uses the other side, or moves closer, where its own would lie over another view or off the paper); text?: centred (default) or {at: [x, y]} from the view's centre; text_to_mm?: [x, y], where its text's centre goes, or line_through_mm?: [x, y], a point its line, arc or leader passes through, in paper mm from the sheet's lower-left corner, as edit's drag (instead of offset_mm and text; not a set's yet); decimals?: 0..6 (default 2); text_height?: the height its text is set at, in millimetres, 1 to 50 (default: the drawing's); length_format?: decimal (with its own decimals) or fractional_inch, where the drawing's unit is the inch (default: the drawing's), with fraction_denominator?: 2, 4, 8, 16, 32 or 64; override_text?: its text, in which {value} is its measured number as it reads alone (Ø12.00), so `2× {value} THRU` follows the model, and {{ and }} are a brace each (not a chain's or a set's); first_end?, second_end?: how its lines end at the first thing it measures from and at the other end, each over its sheet's, filled_arrow, closed_arrow, open_arrow, oblique, dot, open_circle or none (a chain's or a set's at every member; a radius has a first end only, a diameter's first is the rim nearest its text, and an ordinate set has neither); tolerance?: {plus, minus}, {upper, lower} (in the drawing's units, degrees for an angle) or {fit: \"H7\"} shown in ISO 129-1 layout (not a chain's or a set's); role?: normal (default), auxiliary (a reference dimension, in parentheses) or exact (a basic dimension, boxed), never with a tolerance (not a chain's or a set's); dry_run?: true to answer what it would add, adding nothing (no id is taken, no undo step) → what drawing.dimension.inspect answers for it. Saved by the edges' names, never the points picked; one the \
             view can't measure, or on a part it doesn't draw, is refused. For cylinder, faces and silhouettes dimensions, a drag can refuse a line between the measured ends. If so, place it past an end. This is the way to dimension a view, never a free line or text note; drawing.dimension.from_model brings the model's own dimensions in. One undo step; no model is evaluated.",
        ),
    CommandSpec::new(EDIT, "Edit Drawing Dimension", crate::checked!("drawing.dimension.edit", edit)).begins_edit_when(crate::edit_start::changes_editor_fields)
        .icon("dimension")
        .in_drawing()
        .doc_only()
        .contract(&EDIT_CONTRACT)
        .output(output_schema_for::<EditResult>)
        .params(
            "dimension: its id; set: {offset_mm?: signed, as add's, on the view's own axes (positive above or left, and a turned view turns those sides with it; an ordinate set uses the other side, or moves closer, where its own would lie over another view or off the paper), text?: centred or {at: [x, y]}, decimals?: 0..6, text_height?: the height its text is set at, in millimetres, 1 to 50, or null to set it at the drawing's again, length_format?: decimal or fractional_inch, or null to write its length as the drawing does again, fraction_denominator?: 2, 4, 8, 16, 32 or 64 (alone, the fraction of a fractional one), override_text?: its text ({value} is its measured number as it reads alone, {{ and }} a brace each; without {value} it is shown instead of the number), or null to show the number again; first_end?, second_end?: as add's, each filled_arrow, closed_arrow, open_arrow, oblique, dot, open_circle or none, or null for its sheet's; tolerance?: {plus, minus}, {upper, lower}, {fit: \"H7\"}, or null to remove it; role?: normal, auxiliary (in parentheses) or exact (boxed), an auxiliary or exact one without a tolerance; direction?, reading?: a linear or length dimension's, reading? and other_side?: an angle's, diameter?: a radial dimension's, direction?: a chain's, a set's or a silhouettes one's, targets?: a set's {remove?: [numbers from 0, each once], add?: [corners or centre annotations, as add's]}, taken out first, then added after the rest, the set kept as one dimension; a drag (not a set's yet), instead of offset_mm and text: text_to_mm?: [x, y], where its text's centre goes, or line_through_mm?: [x, y], a point its line, arc or leader (a baseline set's nearest line, the end of an ordinate set's leaders) passes through, each in paper mm from the sheet's lower-left corner, as inspect's layout} → {dimension, changed: [fields]}. For cylinder, faces and silhouettes dimensions, a drag can refuse a line between the measured ends. If so, place it past an end. What it measures stays, a set's targets aside: to measure something else, add a new one; a set its view can't measure after the change, or a target on a part the view doesn't draw, is refused. One undo step, none when nothing changes; no model is evaluated.",
        ),
    CommandSpec::new(REPAIR, "Repair Drawing Dimension", crate::checked!("drawing.dimension.repair", repair)).begins_edit()
        .icon("dimension")
        .in_drawing()
        .doc_only()
        .contract(&REPAIR_CONTRACT)
        .output(output_schema_for::<DimensionResult>)
        .params(
            "dimension: its id, one that reads lost or ambiguous; slot: which of its references, a or b (a linear dimension's corners, \
             an angle's lines, the faces of silhouettes or of faces), edge (a length's or a radial one's), face (a cylinder's, a sphere's or a cone's), origin (a \
             set's), a chain's point or a set's target by its number from 0, circle (a pitch one's), or a or b (a dimension between centres' ends, an angle's \
             lines between centre lines), one that no longer finds the one thing it names; pick: what that reference names \
             now, {edge}, {corner} or {face} (an angle's axis takes a face of its cylinder or cone, its edge an edge), each as add takes it but without path \
             (it keeps its own), or for a deleted centre annotation another of the same view by its id, {centre: {mark}, {line_end: {line, end: a or b}}, \
             {line}, {circle} or {radius: {circle, hole}}}, as add names them; a candidate inspect lists of the slot's kind passes back as it stands → \
             what drawing.dimension.inspect answers for it. Saved by name; its id, \
             view, place and settings stay, and one the view can't measure is refused. One undo step; no model is evaluated.",
        ),
    CommandSpec::new(INSPECT, "Inspect Drawing Dimension", crate::checked!("drawing.dimension.inspect", inspect))
        .icon("inspect")
        .in_drawing()
        .noundo()
        .doc_only()
        .contract(&INSPECT_CONTRACT)
        .output(output_schema_for::<DimensionResult>)
        .params(
            "dimension: its id → {dimension, view, record: as saved, status: ok, overridden, ambiguous, suppressed, failed, lost or unmeasurable, \
             why?, value? (model mm, or degrees for an angle; a chain's overall, a set's farthest target), foreshortened?, first_end, second_end: how its lines end at each end, its own or its sheet's, text? (none for a chain or a set; its text with {value} filled in), measured_text?: its number as it reads with no text of its own, members?: a chain's [{value, text}] from its first point, or a set's for each target, last_good? (the value it last read, kept when the design is saved, when it has none now), exact, candidates?: [{edge: {body, index}}, {corner: [x, y, z]} or {face: {body, index}}]: \
             what an ambiguous name finds, or a lost one's leads; one of a slot's kind passes back to drawing.dimension.repair as it \
             stands, warnings?: its view edited since to leave out a part it measures, layout?: where it sits on its view's sheet \
             now, in paper mm from the sheet's lower-left corner, its lines before an arrowhead stops one: {extension_lines, \
             dimension_lines: [[[x, y], ..]], arrows: [{tip, points: the unit direction, end: first or second}], text_boxes: [[4 corners]]: start and end \
             on the line's side, then end and start on the far side} (none when it isn't drawn; one the sheet leaves out for its \
             limits, or on a view whose lines fail, still has one, and drawing.scene's drawn says; none while its text waits for a \
             font, which is never waited for here), layout_why?: why it has no layout, or no box for its text, when status \
             doesn't say}. Read-only; no model is evaluated.",
        ),
];

/// Whether body `name`, placed through `path`, counts when a corner is named on `drawn`: every
/// body when the view could not be resolved, otherwise the bodies that view draws (#25952).
fn body_is_drawn(drawn: Option<&crate::drawing_view::DrawnView>, path: &[u64], name: &str) -> bool {
    drawn.is_none_or(|view| crate::drawing_view::left_out(view, path, name).is_none())
}

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let request: AddParams = crate::schema::read(ADD, p)?;
    if request.dry_run == Some(true) {
        // As selection.delete and sketch.trim.path: the add itself, on a copy of the session, so the
        // answer is the add's and nothing it takes (an id, an undo step, a last good value) stays.
        let mut reply = added(&mut s.scratch(), request)?;
        reply["dry_run"] = json!(true);
        return Ok(reply);
    }
    added(s, request)
}

/// The dimension `request` asks for, added to the open drawing of `s`, and what inspect answers for it.
fn added(s: &mut Session, request: AddParams) -> Result<Value> {
    let mut record = Drawing::clone(s.drawing(ADD)?);
    let view = request.view.0;
    record.view(view).ok_or_else(|| bad(ADD, format!("the drawing has no view {}", ids::encode(view))))?;
    // Read on the session its view draws from, as the dimension is, so before the picks borrow `s`.
    let overall = match &request.kind {
        KindParam::Overall { body, path, direction } => Some(overall_kind(s, &record, view, body, path, *direction == Some(OverallAxis::Vertical))?),
        _ => None,
    };
    let is_overall = overall.is_some();
    // Which bodies this view draws, before the picks borrow `s`. A corner two bodies share is the
    // one the view draws (#25952). A view that can't be resolved keeps today's errors.
    let drawn = crate::drawing_view::drawn_view(s, &record, view).ok();
    let (doc, model) = (&s.doc, &s.model);
    let edge = |e: &EdgeParam| doc.edge_reference(model, &e.pick, &e.path).map_err(|why| bad(ADD, why.to_string()));
    let corner = |c: &CornerParam| {
        doc.corner_reference_on(model, &c.pick, &c.path, drawn.as_ref().map(|d| &d.view), |name| body_is_drawn(drawn.as_ref(), &c.path, name))
            .map_err(|why| bad(ADD, why.to_string()))
    };
    let face = |f: &FaceParam| doc.face_reference(model, &f.pick, &f.path).map_err(|why| bad(ADD, why.to_string()));
    // A chain's point or a set's: a centre annotation of the view, or a corner.
    let set_point = |p: &SetPointParam| match p {
        SetPointParam::Corner(c) => corner(c),
        SetPointParam::Centre(pick) => centre_point(&record, Some(view), pick, ADD),
    };
    let arm = |a: &ArmParam| match a {
        ArmParam::Edge(e) => edge(e).map(AngleArm::Edge),
        ArmParam::Line(line) => doc.line_reference(model, line).map(AngleArm::from).map_err(|why| bad(ADD, why.to_string())),
    };
    let choose_diameter = matches!(request.kind, KindParam::Radial { diameter: None, .. });
    // The flat a flat pattern dimension names its places on: its view's body's, read only for one.
    let flat_kind = matches!(request.kind, KindParam::FlatDistance { .. } | KindParam::FlatLength { .. } | KindParam::FlatRadial { .. });
    let flat = if flat_kind { flat_of_view(s, &record, view) } else { Err(bad(ADD, "not a flat pattern dimension")) };
    let kind = match request.kind {
        KindParam::Linear { a, b, direction, reading } => DimensionKind::Linear {
            a: corner(&a)?,
            b: corner(&b)?,
            direction: direction.unwrap_or(LinearDirection::Aligned),
            reading: reading.unwrap_or(Reading::Projected),
        },
        KindParam::Length { edge: e, direction, reading } => DimensionKind::Length {
            edge: edge(&e)?,
            direction: direction.unwrap_or(LinearDirection::Aligned),
            reading: reading.unwrap_or(Reading::Projected),
        },
        KindParam::Angle { a, b, reading, other_side } => {
            DimensionKind::Angle { a: arm(&a)?, b: arm(&b)?, reading: reading.unwrap_or(Reading::Projected), other_side }
        }
        KindParam::Radial { edge: e, diameter } => DimensionKind::Radial { edge: edge(&e)?, diameter: diameter.unwrap_or(false) },
        KindParam::Pitch { circle, diameter } => {
            on_view(record.centre_circle(circle.0).map(|c| c.view), Some(view), "pitch circle", circle.0, ADD)?;
            // A pitch circle is dimensioned by its diameter, the PCD, unless asked otherwise.
            DimensionKind::Pitch { circle: circle.0, diameter: diameter.unwrap_or(true) }
        }
        KindParam::Centres { a, b, direction, reading } => {
            let end_of = |end: CentreEndParam| centre_end(&record, Some(view), end, ADD, &corner, &edge);
            let (a, b) = (end_of(a)?, end_of(b)?);
            let (direction, reading) = (direction.unwrap_or(LinearDirection::Aligned), reading.unwrap_or(Reading::Projected));
            check_centres(&a, &b, direction, reading).map_err(|why| bad(ADD, why.to_string()))?;
            DimensionKind::Centres { a, b, direction, reading }
        }
        KindParam::CentreAngle { a, b, reading, other_side } => {
            let line_of = |line: AngleLineParam| angle_line(&record, Some(view), line, ADD, &edge);
            let (a, b) = (line_of(a)?, line_of(b)?);
            check_centre_angle(&a, &b).map_err(|why| bad(ADD, why.to_string()))?;
            DimensionKind::CentreAngle { a, b, reading: reading.unwrap_or(Reading::Projected), other_side }
        }
        KindParam::Cylinder { face: f } => DimensionKind::Cylinder { face: face(&f)? },
        KindParam::Sphere { face: f } => DimensionKind::Sphere { face: face(&f)? },
        KindParam::Cone { face: f } => DimensionKind::Cone { face: face(&f)? },
        KindParam::Torus { face: f } => DimensionKind::Torus { face: face(&f)? },
        KindParam::Silhouettes { a, b, direction } => {
            let silhouette = |s: &SilhouetteParam| face(&s.face).map(|face| Silhouette { face, side: s.side });
            doc.silhouettes_kind(model, silhouette(&a)?, silhouette(&b)?, direction).map_err(|why| bad(ADD, why.to_string()))?
        }
        KindParam::Faces { a, b, direction } => {
            DimensionKind::Faces { a: face(&a)?, b: face(&b)?, direction: direction.unwrap_or(LinearDirection::Aligned) }
        }
        KindParam::Overall { .. } => overall.ok_or_else(|| bad(ADD, "no overall size was worked out"))?,
        KindParam::FlatDistance { a, b, direction } => {
            let (body, flat) = flat?;
            let (a, b) = (flat_place(&flat, a)?, flat_place(&flat, b)?);
            DimensionKind::FlatDistance { body, a, b, direction: direction.unwrap_or(LinearDirection::Aligned) }
        }
        KindParam::FlatLength { line, direction } => {
            let (body, flat) = flat?;
            DimensionKind::FlatLength { body, line: flat_place(&flat, line)?, direction: direction.unwrap_or(LinearDirection::Aligned) }
        }
        KindParam::FlatRadial { hole, diameter } => {
            let (body, flat) = flat?;
            DimensionKind::FlatRadial { body, hole: flat_place(&flat, hole)?, diameter: diameter.unwrap_or(true) }
        }
        KindParam::Chain { points, direction } => {
            // Counted before any point is looked up.
            check_chain_length(points.len()).map_err(|why| bad(ADD, why.to_string()))?;
            let points = points.iter().map(set_point).collect::<Result<_>>()?;
            DimensionKind::Chain { points, direction: direction.unwrap_or(LinearDirection::Aligned) }
        }
        KindParam::Baseline { origin, targets, direction } => {
            // Counted before any target is looked up.
            check_set_targets(SetKind::Baseline, targets.len()).map_err(|why| bad(ADD, why.to_string()))?;
            let targets = targets.iter().map(set_point).collect::<Result<_>>()?;
            DimensionKind::Baseline { origin: set_point(&origin)?, targets, direction: direction.unwrap_or(LinearDirection::Aligned) }
        }
        KindParam::Ordinate { origin, targets, direction } => {
            check_set_targets(SetKind::Ordinate, targets.len()).map_err(|why| bad(ADD, why.to_string()))?;
            let targets = targets.iter().map(set_point).collect::<Result<_>>()?;
            DimensionKind::Ordinate { origin: set_point(&origin)?, targets, direction: direction.unwrap_or(LinearDirection::Aligned) }
        }
    };
    let drag = match (request.text_to_mm, request.line_through_mm) {
        (Some(_), Some(_)) => return Err(bad(ADD, "`text_to_mm` and `line_through_mm` are a drag each: give one")),
        (Some(to), None) => Some(Drag::Text(to.0)),
        (None, Some(through)) => Some(Drag::Line(through.0)),
        (None, None) => None,
    };
    if drag.is_some() && (request.offset_mm.is_some() || request.text.is_some()) {
        return Err(bad(ADD, "a drag sets `offset_mm` and `text` itself: give the drag or them"));
    }
    let fit_sheet = drag.is_none()
        && (is_overall
            || matches!(
                kind,
                DimensionKind::Radial { .. } | DimensionKind::Pitch { .. } | DimensionKind::Chain { .. } | DimensionKind::Baseline { .. }
            ));
    // A pitch circle's dimension starts with the drawing's text for new ones, as its own copy.
    let override_text = match kind {
        DimensionKind::Pitch { .. } => request.override_text.or_else(|| Some(record.pitch_text().to_owned())),
        _ => request.override_text,
    };
    let units = s.doc.drawing_units(&record).to_string();
    let tolerance = request.tolerance.map(|tol| convert_tolerance(tol, &kind, &units, ADD)).transpose()?;
    let role = request.role.map(RoleParam::role);
    // Its own length format (#27833), read as `drawing.set` reads the drawing's: a fraction alone
    // goes with a drawing that is fractional.
    let length_format = (request.length_format.is_some() || request.fraction_denominator.is_some())
        .then(|| super::drawing::length_format(ADD, record.length_format, request.length_format.as_deref(), request.fraction_denominator))
        .transpose()?;
    let new = NewDimension {
        view,
        kind,
        offset_mm: request.offset_mm,
        text: request.text,
        decimals: request.decimals,
        override_text,
        text_height: request.text_height,
        length_format,
        tolerance,
        role,
        first_end: request.first_end.map(|style| style.0),
        second_end: request.second_end.map(|style| style.0),
        choose_diameter,
        fit_sheet,
    };
    let (mut dimension, _) = placed(s, &mut record, ADD, new)?.map_err(Refused::error)?;
    let id = dimension.id;
    // Placed where the pointer puts its text, by the drag that moves a placed one.
    if let Some(drag) = drag {
        let mut staged = record.clone();
        staged.add_dimensions([Arc::new(dimension.clone())]);
        (dimension.offset_mm, dimension.text) = drag_on_sheet(s, &staged, id, drag, ADD)?;
    }
    s.edit_drawing(ADD, |d| {
        d.add_dimensions([Arc::new(dimension)]);
        Ok(())
    })?;
    answer(s, ADD, id)
}

/// Refuses, for `cmd`, a centre annotation `named` `id` that the drawing doesn't have (`on`, its
/// view, is none) or that is on a view other than `view`: a dimension names one on its own view. With
/// no `view` (a repair's) the drawing's own check refuses another view.
fn on_view(on: Option<u64>, view: Option<u64>, named: &str, id: u64, cmd: &str) -> Result<()> {
    match (on, view) {
        (None, _) => Err(bad(cmd, format!("the drawing has no {named} {}", ids::encode(id)))),
        (Some(on), Some(view)) if on != view => Err(bad(cmd, format!("{named} {} is on another view", ids::encode(id)))),
        (Some(_), _) => Ok(()),
    }
}

/// End `end` of a dimension between centres on view `view` of `record`, for `cmd`: a centre
/// annotation of the view, by id, or a model point or straight edge, picked as `corner` and `edge`
/// pick them.
fn centre_end(
    record: &Drawing,
    view: Option<u64>,
    end: CentreEndParam,
    cmd: &str,
    corner: &impl Fn(&CornerParam) -> Result<ModelPoint>,
    edge: &impl Fn(&EdgeParam) -> Result<ModelEdge>,
) -> Result<CentreEnd> {
    let line_on = |id: u64| on_view(record.centre_line(id).map(|l| l.view), view, "centre line", id, cmd);
    Ok(match end {
        CentreEndParam::Mark(mark) => {
            on_view(record.centre_mark(mark.0).map(|m| m.view), view, "centre mark", mark.0, cmd)?;
            CentreEnd::Mark(mark.0)
        }
        CentreEndParam::LineEnd { line, end } => {
            line_on(line.0)?;
            let at = ENDS.iter().position(|name| *name == end).and_then(|at| u8::try_from(at).ok());
            CentreEnd::LineEnd { line: line.0, end: at.ok_or_else(|| bad(cmd, "a centre line's `end` is `a` or `b`"))? }
        }
        CentreEndParam::Line(line) => {
            line_on(line.0)?;
            CentreEnd::Line(line.0)
        }
        CentreEndParam::Circle(circle) => {
            on_view(record.centre_circle(circle.0).map(|c| c.view), view, "pitch circle", circle.0, cmd)?;
            CentreEnd::Circle(circle.0)
        }
        CentreEndParam::Point(point) => CentreEnd::Point(corner(&point)?),
        CentreEndParam::Edge(line) => CentreEnd::Edge(edge(&line)?),
    })
}

/// Centre annotation `pick` on view `view` of `record` (none: a repair's), for `cmd`, as an end of a
/// distance between centres names it, or a leader's (#32487): a mark, a line or one of its own ends,
/// or a pitch circle, by id. A pitch circle's radius is only an angle's line.
pub(super) fn centre_annotation(record: &Drawing, view: Option<u64>, pick: &CentrePickParam, cmd: &str) -> Result<CentreEnd> {
    let given = match pick.clone() {
        CentrePickParam::Mark(id) => CentreEndParam::Mark(id),
        CentrePickParam::LineEnd { line, end } => CentreEndParam::LineEnd { line, end },
        CentrePickParam::Line(id) => CentreEndParam::Line(id),
        CentrePickParam::Circle(id) => CentreEndParam::Circle(id),
        CentrePickParam::Radius { .. } => return Err(bad(cmd, "a radius is only an angle's line: give {mark}, {line_end}, {line} or {circle}")),
    };
    centre_end(record, view, given, cmd, &not_a_model_pick::<CornerParam, ModelPoint>, &not_a_model_pick::<EdgeParam, ModelEdge>)
}

/// A chain's point or a set's origin or target on view `view` of `record` (none: a repair's), for
/// `cmd`: centre annotation `pick`, a mark, one of a line's own ends or a pitch circle, checked as a
/// distance between centres checks the same end.
fn centre_point(record: &Drawing, view: Option<u64>, pick: &CentrePickParam, cmd: &str) -> Result<ModelPoint> {
    let given = match pick.clone() {
        CentrePickParam::Mark(id) => CentreEndParam::Mark(id),
        CentrePickParam::LineEnd { line, end } => CentreEndParam::LineEnd { line, end },
        CentrePickParam::Circle(id) => CentreEndParam::Circle(id),
        CentrePickParam::Line(_) | CentrePickParam::Radius { .. } => {
            return Err(bad(cmd, "a chain's or a set's point is a point: give {mark}, {line_end} or {circle}"));
        }
    };
    let end = centre_end(record, view, given, cmd, &not_a_model_pick::<CornerParam, ModelPoint>, &not_a_model_pick::<EdgeParam, ModelEdge>)?;
    end.point().map(ModelPoint::Centre).ok_or_else(|| bad(cmd, "a chain's or a set's point is a point: give {mark}, {line_end} or {circle}"))
}

/// Line `line` of an angle between centre lines on view `view` of `record`, for `cmd`: a centre
/// line, or a radius of a pitch circle of the view through one of its holes, by id, or a straight
/// edge picked as `edge` picks one.
fn angle_line(
    record: &Drawing,
    view: Option<u64>,
    line: AngleLineParam,
    cmd: &str,
    edge: &impl Fn(&EdgeParam) -> Result<ModelEdge>,
) -> Result<AngleLine> {
    Ok(match line {
        AngleLineParam::Line(line) => {
            on_view(record.centre_line(line.0).map(|l| l.view), view, "centre line", line.0, cmd)?;
            AngleLine::Line(line.0)
        }
        AngleLineParam::Edge(picked) => AngleLine::Edge(edge(&picked)?),
        AngleLineParam::Radius { circle, hole } => {
            let named = record.centre_circle(circle.0);
            on_view(named.map(|c| c.view), view, "pitch circle", circle.0, cmd)?;
            let through = named.and_then(|c| c.holes.get(hole)).cloned();
            let hole = through.ok_or_else(|| bad(cmd, format!("pitch circle {} has no hole {hole}", ids::encode(circle.0))))?;
            AngleLine::Radius { circle: circle.0, hole }
        }
    })
}

/// The body a flat pattern view `view` of `record` draws, and its flat's places: refused on any
/// other view, and where the body's flat can't be read.
fn flat_of_view(s: &Session, record: &Drawing, view: u64) -> Result<(String, FlatFeatures)> {
    let resolved = record.resolve_view(view).map_err(|e| bad(ADD, e.to_string()))?;
    let Some(of) = resolved.flat else {
        return Err(bad(ADD, "a flat pattern dimension goes on a flat pattern view: this view draws the model, so dimension it by its edges"));
    };
    let state = s.model.state();
    let sheet = state.surface_sheets.iter().find(|sheet| sheet.body == of.body);
    let sheet = sheet.ok_or_else(|| bad(ADD, solidcraft_doc::sheet::not_sheet_metal(&of.body)))?;
    sheet.flat_matches_body()?;
    Ok((of.body, FlatFeatures::of(sheet)))
}

/// The place `param` names on `flat`: the nearest of its kind to its point, or bend by its number.
fn flat_place(flat: &FlatFeatures, param: FlatPlaceParam) -> Result<FlatRef> {
    let p = |[x, y]: [f64; 2]| Vec2::new(x, y);
    let nearest = |at: [f64; 2], kind: FlatKind| flat.nearest(p(at), f64::INFINITY, &[kind]);
    let (found, kind) = match param {
        FlatPlaceParam::Edge(at) => (nearest(at, FlatKind::Edge), FlatKind::Edge),
        FlatPlaceParam::Corner(at) => (nearest(at, FlatKind::Corner), FlatKind::Corner),
        FlatPlaceParam::Hole(at) => (flat.hole_at(p(at)), FlatKind::Hole),
        FlatPlaceParam::Bend(BendParam::At(at)) => (nearest(at, FlatKind::Bend), FlatKind::Bend),
        FlatPlaceParam::Bend(BendParam::Number(n)) => {
            let none = || bad(ADD, format!("the flat pattern has no bend {n}: its bend table numbers them from 1"));
            return flat.bend(n).ok_or_else(none);
        }
    };
    let what = match kind {
        FlatKind::Edge => "straight edge",
        FlatKind::Bend => "bend line",
        FlatKind::Corner => "corner between straight edges",
        FlatKind::Hole => "round cut-out",
    };
    found.ok_or_else(|| bad(ADD, format!("the flat pattern has no {what}")))
}

/// The kind of an overall width or height of `body` on view `view` of `record`: its two bounding
/// faces, flat or round, the diameter of the one round that bounds it, or its two extreme corners
/// ([`solidcraft_doc::Document::overall_kind`]), found on the session the view draws from.
fn overall_kind(s: &mut Session, record: &Drawing, view: u64, body: &str, path: &[u64], vertical: bool) -> Result<DimensionKind> {
    let basis = record.resolve_view(view).map_err(|why| bad(ADD, why.to_string()))?.basis;
    let mut sessions = crate::drawing_view::ViewSessions::new(s);
    let from = sessions.of_view(record, view);
    from.doc.overall_kind(&from.model, body, path, &basis, vertical).map_err(|why| bad(ADD, why.to_string()))
}

/// A new dimension before it is placed: its view, what it measures, and what the request gave of
/// the rest.
pub(crate) struct NewDimension {
    pub view: u64,
    pub kind: DimensionKind,
    pub offset_mm: Option<f64>,
    pub text: Option<TextPlace>,
    pub decimals: Option<u8>,
    pub override_text: Option<String>,
    /// The height its text is set at; the drawing's when none.
    pub text_height: Option<f64>,
    /// How it writes its length; the drawing's when none.
    pub length_format: Option<LengthFormat>,
    pub tolerance: Option<DimensionTolerance>,
    /// Auxiliary or exact; normal when none.
    pub role: Option<DimensionRole>,
    /// How its lines end at each end over its sheet's, when given.
    pub first_end: Option<EndStyle>,
    pub second_end: Option<EndStyle>,
    /// A radial dimension whose diameter is left to the default.
    pub choose_diameter: bool,
    /// A radial, overall, chain or baseline dimension placed without a drag.
    pub fit_sheet: bool,
}

/// Why [`placed`] won't place a new dimension, as the command would say it.
pub(crate) enum Refused {
    /// Its view doesn't draw what it measures.
    NotDrawn(EngineError),
    /// Its view can't measure it.
    Unmeasurable(EngineError),
}

impl Refused {
    pub(crate) fn error(self) -> EngineError {
        match self {
            Refused::NotDrawn(e) | Refused::Unmeasurable(e) => e,
        }
    }
}

/// `new` as `drawing.dimension.add` places it on `record`, with how it reads, and nothing added:
/// refused when its view doesn't draw what it measures or can't measure it; a new id; a radial one
/// a diameter when it is a whole circle, if left to the default; a linear, length or chain one,
/// with no offset given, on the side away from what it measures. A single linear, radial or overall
/// dimension, chain or baseline uses the other side if only that side fits in the drawing space.
/// A chain or baseline can also move in closer. It is read on `record` itself,
/// which is left as it was, on the session its view draws from, so on a view that draws its parts
/// apart it measures them where the view draws them (#13048). One rule for every command that adds
/// a dimension.
pub(crate) fn placed(
    s: &mut Session,
    record: &mut Drawing,
    cmd: &str,
    new: NewDimension,
) -> Result<std::result::Result<(Dimension, Option<Resolved>), Refused>> {
    if let Err(e) = check_drawn(s, record, new.view, new.kind.references(), cmd) {
        return Ok(Err(Refused::NotDrawn(e)));
    }
    let id = record.allocate_id(&mut s.ids).map_err(|e| bad(cmd, e.to_string()))?;
    let mut dimension = Dimension {
        id,
        view: new.view,
        kind: new.kind,
        offset_mm: new.offset_mm.unwrap_or(DEFAULT_OFFSET_MM),
        text: new.text.unwrap_or(TextPlace::Centred),
        decimals: new.decimals.unwrap_or(DEFAULT_DECIMALS),
        override_text: new.override_text,
        tolerance: new.tolerance,
        role: new.role.unwrap_or_default(),
        last_good: None,
        from_model: None,
        text_height: new.text_height,
        length_format: new.length_format,
        first_end: new.first_end,
        second_end: new.second_end,
    };
    // Read before it is added: a dimension its view can't measure would show nothing. Its id is the
    // newest, so taking it out again leaves the record as it was.
    let mut sessions = crate::drawing_view::ViewSessions::new(s);
    let from = sessions.of_view(record, new.view);
    let mut resolve = |dimension: &Dimension| {
        record.add_dimensions([Arc::new(dimension.clone())]);
        let read = from.doc.resolve_dimensions(&from.model, record, &[id]).map_err(|e| bad(cmd, e.to_string()));
        record.dimensions.retain(|d| d.id != id);
        read
    };
    let mut read = resolve(&dimension)?;
    // A new dimension measures what is there now: one a stale centre annotation leaves lost would
    // save with no value.
    if let Some(Status::Unmeasurable(why) | Status::Lost(why, _)) = read.first().map(|r| &r.status) {
        return Ok(Err(Refused::Unmeasurable(bad(cmd, why.clone()))));
    }
    let fit_sheet =
        new.offset_mm.is_none() && (new.fit_sheet || matches!(dimension.kind, DimensionKind::Linear { .. } | DimensionKind::Centres { .. }));
    if new.choose_diameter
        && let DimensionKind::Radial { diameter, .. } = &mut dimension.kind
        && read.first().is_some_and(|r| diameter_by_default(&r.points))
    {
        *diameter = true;
        if fit_sheet {
            // The diameter's value and symbol determine the bounds of its text.
            read = resolve(&dimension)?;
        }
    }
    if let Some(resolved) = read.first()
        && let Err(why) = super::drawing_break::check_dimension_anchors(record, &dimension, resolved, cmd)
    {
        return Ok(Err(Refused::NotDrawn(why)));
    }
    if new.offset_mm.is_none()
        && let DimensionKind::Linear { direction, .. }
        | DimensionKind::Centres { direction, .. }
        | DimensionKind::Length { direction, .. }
        | DimensionKind::Chain { direction, .. }
        | DimensionKind::Baseline { direction, .. }
        | DimensionKind::Ordinate { direction, .. } = &dimension.kind
        && let Some(r) = read.first()
    {
        dimension.offset_mm = DEFAULT_OFFSET_MM * side_by_default(from, record, new.view, *direction, &r.points);
    }
    if new.offset_mm.is_none()
        && let DimensionKind::FlatDistance { direction, .. } | DimensionKind::FlatLength { direction, .. } = &dimension.kind
        && let Some(r) = read.first()
        && let Some(offset) = outside_the_flat(from, record, new.view, *direction, &r.points)
    {
        dimension.offset_mm = offset;
    }
    if fit_sheet
        && let Some(r) = read.first()
        && let Some(offset) = fitting_offset(s, record, &dimension, r, cmd)
    {
        dimension.offset_mm = offset;
    }
    Ok(Ok((dimension, read.into_iter().next())))
}

/// A new dimension's fallback offset when its full paper layout crosses the border. Try the opposite
/// side first, then try a chain or baseline closer on each side, as for an ordinate set.
/// A placement we cannot lay out leaves the default alone.
fn fitting_offset(s: &Session, d: &Drawing, dimension: &Dimension, resolved: &Resolved, cmd: &str) -> Option<f64> {
    let sheet = crate::drawing_view::sheet(d, d.view(dimension.view)?.sheet, cmd).ok()?;
    // Single linear dimensions also need to clear the title block.
    let room = if matches!(dimension.kind, DimensionKind::Linear { .. } | DimensionKind::Centres { .. }) {
        Room::on(sheet, cmd).ok()?
    } else {
        Room { space: sheet.drawing_space().ok()?, block: None }
    };
    let on = crate::drawing_view::view_on_sheet(s, d, dimension.view, dimension.kind.flat_body().is_none(), cmd).ok()?;
    let fonts = PaperFonts::new(&d.font, &d.language, false);
    let text_height_mm = crate::drawing_dimension_paper::text_height_mm(d, dimension);
    let fits = |dimension: &Dimension| {
        let paper = paper_group(
            dimension,
            resolved,
            &on.frame,
            on.rotation,
            on.breaks.as_ref(),
            on.line_group,
            d.dimension_ends(dimension),
            TextDirection::of(d),
            &fonts,
            Default::default(),
            text_height_mm,
        )?;
        let bounds = crate::drawing_scene::group_bounds(&paper.group, &paper.fonts);
        if paper.pending || bounds.is_empty() {
            return None;
        }
        Some(room.holds(&Aabb2 { min: bounds.min + on.centre, max: bounds.max + on.centre }))
    };
    if fits(dimension)? {
        return None;
    }
    let mut candidate = dimension.clone();
    let mut fits_at = |offset| {
        candidate.offset_mm = offset;
        fits(&candidate)
    };
    let offset = dimension.offset_mm;
    if fits_at(-offset)? {
        return Some(-offset);
    }
    if matches!(dimension.kind, DimensionKind::Chain { .. } | DimensionKind::Baseline { .. }) {
        let nearest = crate::drawing_dimension_paper::stack_mm_for(text_height_mm);
        for side in [offset.signum(), -offset.signum()] {
            let mut distance = offset.abs() - SET_STEP_MM;
            while distance >= nearest {
                let offset = side * distance;
                if fits_at(offset)? {
                    return Some(offset);
                }
                distance -= SET_STEP_MM;
            }
        }
    }
    None
}

fn repair(s: &mut Session, p: &Value) -> Result<Value> {
    let request: RepairParams = crate::schema::read(REPAIR, p)?;
    let id = request.dimension.0;
    let unknown = || no_dimension(REPAIR, id);
    let d = s.drawing(REPAIR)?;
    let view = d.dimension(id).ok_or_else(unknown)?.view;
    let read = crate::drawing_view::ViewSessions::new(s)
        .read_on(d, &[(id, view)], solidcraft_doc::Document::resolve_dimensions)
        .map_err(|e| bad(REPAIR, e.to_string()))?;
    let now = read.into_iter().next().map(|r| r.status).ok_or_else(unknown)?;
    repair_reference(s, REPAIR, now, |s, copy| {
        let view = copy.dimension(id).map(|d| d.view).ok_or_else(unknown)?;
        let drawn = crate::drawing_view::drawn_view(s, copy, view).ok();
        let record = copy.dimension_index(id).and_then(|at| copy.dimensions.get_mut(at)).map(Arc::make_mut).ok_or_else(unknown)?;
        slot(&mut record.kind, request.slot)?.take(s, REPAIR, &request.pick, drawn.as_ref())?;
        // As add has it: two silhouettes of one cylinder are its diameter, a cylinder dimension.
        if let DimensionKind::Silhouettes { a, b, .. } = &record.kind
            && let Ok(DimensionKind::Cylinder { .. }) = s.doc.silhouettes_kind(&s.model, a.clone(), b.clone(), None)
        {
            return Err(bad(REPAIR, "both silhouettes would be on one cylinder: its diameter is a dimension of its own (add one)"));
        }
        // As add has it: the pair's own rule before the read, so one end or line twice says so.
        match &record.kind {
            DimensionKind::Centres { a, b, direction, reading } => check_centres(a, b, *direction, *reading),
            DimensionKind::CentreAngle { a, b, .. } => check_centre_angle(a, b),
            _ => Ok(()),
        }
        .map_err(|why| bad(REPAIR, why.to_string()))?;
        // Read before it is kept, as add does: a reference its view can't measure would show nothing.
        let read = crate::drawing_view::ViewSessions::new(s)
            .read_on(copy, &[(id, view)], solidcraft_doc::Document::resolve_dimensions)
            .map_err(|e| bad(REPAIR, e.to_string()))?;
        if let Some(resolved) = read.first() {
            if let Status::Unmeasurable(why) = &resolved.status {
                return Err(bad(REPAIR, why.clone()));
            }
            let dimension = copy.dimension(id).ok_or_else(unknown)?;
            super::drawing_break::check_dimension_anchors(copy, dimension, resolved, REPAIR)?;
        }
        Ok(())
    })?;
    answer(s, REPAIR, id)
}

/// One reference of a record on a copy of the open drawing, for a repair to put a new name into.
pub(super) enum Slot<'a> {
    Edge(&'a mut ModelEdge),
    Point(&'a mut ModelPoint),
    Face(&'a mut ModelFace),
    /// An angle's line: an edge, or a cylinder's or cone's axis by its face.
    Arm(&'a mut AngleArm),
    /// A centre annotation the dimension names by its id.
    Centre(CentreSlot<'a>),
}

/// A centre annotation a dimension names by its id, for a repair to name another in its place: an
/// end of a dimension between centres, a centre line or radius of an angle, a pitch circle's
/// dimension's circle, or a chain's or a set's centre point. A model reference among them is a model
/// slot ([`Slot::Point`], [`Slot::Edge`]).
pub(super) enum CentreSlot<'a> {
    End(&'a mut CentreEnd),
    Point(&'a mut ModelPoint),
    Line(&'a mut AngleLine),
    Circle(&'a mut u64),
}

impl CentreSlot<'_> {
    /// Whether what it names is still in drawing `d`: a radius's circle still going through its hole,
    /// and the hole still found in `model`.
    fn still_there(&self, d: &Drawing, doc: &solidcraft_doc::Document, model: &solidcraft_doc::Model) -> bool {
        let end_there = |end: &CentreEnd| match end {
            CentreEnd::Mark(id) => d.centre_mark(*id).is_some(),
            CentreEnd::LineEnd { line: id, .. } | CentreEnd::Line(id) => d.centre_line(*id).is_some(),
            CentreEnd::Circle(id) => d.centre_circle(*id).is_some(),
            CentreEnd::Point(point) => doc.finds_one_point(model, point),
            CentreEnd::Edge(edge) => doc.finds_one(model, Reference::Edge(edge)),
        };
        match self {
            CentreSlot::End(end) => end_there(end),
            CentreSlot::Point(point) => match &**point {
                ModelPoint::Centre(centre) => end_there(&CentreEnd::from(centre)),
                point => doc.finds_one_point(model, point),
            },
            CentreSlot::Line(line) => match &**line {
                AngleLine::Line(id) => d.centre_line(*id).is_some(),
                AngleLine::Radius { circle, hole } => {
                    d.centre_circle(*circle).is_some_and(|c| c.holes.contains(hole)) && doc.finds_one(model, Reference::Edge(hole))
                }
                AngleLine::Edge(edge) => doc.finds_one(model, Reference::Edge(edge)),
            },
            CentreSlot::Circle(id) => d.centre_circle(**id).is_some(),
        }
    }

    /// `pick`, a centre annotation of drawing `d`, named in its place for `cmd`, as add names one. An
    /// annotation on another view than the dimension's is refused by the drawing's own check.
    fn put(self, d: &Drawing, cmd: &str, pick: &CentrePickParam) -> Result<()> {
        match self {
            CentreSlot::End(end) => *end = centre_annotation(d, None, pick, cmd)?,
            CentreSlot::Line(line) => {
                let given = match pick.clone() {
                    CentrePickParam::Line(id) => AngleLineParam::Line(id),
                    CentrePickParam::Radius { circle, hole } => AngleLineParam::Radius { circle, hole },
                    _ => return Err(bad(cmd, "an angle's line is a centre line or a pitch circle's radius: give {line} or {radius}")),
                };
                *line = angle_line(d, None, given, cmd, &not_a_model_pick::<EdgeParam, ModelEdge>)?;
            }
            CentreSlot::Point(point) => *point = centre_point(d, None, pick, cmd)?,
            CentreSlot::Circle(circle) => {
                let CentrePickParam::Circle(id) = pick else {
                    return Err(bad(cmd, "a pitch circle's dimension measures a pitch circle: give {circle}"));
                };
                on_view(d.centre_circle(id.0).map(|c| c.view), None, "pitch circle", id.0, cmd)?;
                *circle = id.0;
            }
        }
        Ok(())
    }
}

/// What a repair of a centre annotation answers for a pick of another kind.
const CENTRE_REFERENCE: &str = "this reference is a centre annotation: give {centre: …}";

/// What a centre annotation's repair answers for a model pick, which its slot never takes: the
/// annotation is named again by another one ([`CentreSlot::put`] gives only those).
fn not_a_model_pick<T, U>(_: &T) -> Result<U> {
    Err(bad(REPAIR, "a centre annotation is named again by another: give {centre: …}"))
}

impl Slot<'_> {
    /// `pick` named as `add` names one, on the reference's own occurrence path, and put in its
    /// place. A reference that still finds the one thing it names is kept, and a pick of another
    /// kind is refused, naming the kind it takes. `drawn` is the view as it draws, when the caller
    /// has one: a corner is then the body that view draws (#25952). None counts every body.
    pub(super) fn take(self, s: &Session, cmd: &str, pick: &PickParam, drawn: Option<&crate::drawing_view::DrawnView>) -> Result<()> {
        let (doc, model) = (&s.doc, &s.model);
        let finds_one = match &self {
            Slot::Edge(edge) => doc.finds_one(model, Reference::Edge(edge)),
            Slot::Point(point) => doc.finds_one_point_on(model, point, drawn.map(|d| &d.view)),
            Slot::Face(face) => doc.finds_one(model, Reference::Face(face)),
            Slot::Centre(centre) => {
                if centre.still_there(s.drawing(cmd)?, doc, model) {
                    return Err(bad(cmd, "this centre annotation is still there: repair the annotation itself when it lost its hole"));
                }
                false
            }
            Slot::Arm(arm) => doc.finds_one(model, arm.reference()),
        };
        if finds_one {
            return Err(bad(cmd, "this reference still finds what it names: only a lost or ambiguous one is repaired"));
        }
        let named = |why: solidcraft_doc::DocError| bad(cmd, why.to_string());
        match (self, pick) {
            (Slot::Edge(edge), PickParam::Edge(p)) => *edge = doc.edge_reference(model, p, &edge.path).map_err(named)?,
            (Slot::Point(point), PickParam::Corner(p)) => {
                if let CornerPick::Intersection { a, b } = p {
                    let (path_a, path_b) = match &*point {
                        ModelPoint::Intersection(old) => (old.intersection.a.path().to_vec(), old.intersection.b.path().to_vec()),
                        ModelPoint::Body(old) => (old.path.clone(), old.path.clone()),
                        ModelPoint::Crossing(old) => (old.crossing.edge.path.clone(), old.crossing.edge.path.clone()),
                        ModelPoint::Centre(_) => return Err(bad(cmd, CENTRE_REFERENCE)),
                    };
                    let with_path = |line: &LinePick, path: Vec<u64>| match line {
                        LinePick::Edge { pick, .. } => LinePick::Edge { pick: pick.clone(), path },
                        LinePick::Axis { pick, .. } => LinePick::Axis { pick: pick.clone(), path },
                    };
                    let repaired = CornerPick::Intersection { a: with_path(a, path_a), b: with_path(b, path_b) };
                    *point = doc.corner_reference_drawn(model, &repaired, &[], |_| true).map_err(named)?;
                } else {
                    let path = match &*point {
                        ModelPoint::Body(old) => old.path.clone(),
                        ModelPoint::Crossing(old) => old.crossing.edge.path.clone(),
                        ModelPoint::Intersection(old) if old.intersection.a.path() == old.intersection.b.path() => old.intersection.a.path().to_vec(),
                        ModelPoint::Intersection(_) => {
                            return Err(bad(
                                cmd,
                                "this intersection spans two occurrences: repair it with {corner: {intersection: …}} or add a new dimension",
                            ));
                        }
                        ModelPoint::Centre(_) => return Err(bad(cmd, CENTRE_REFERENCE)),
                    };
                    *point =
                        doc.corner_reference_on(model, p, &path, drawn.map(|d| &d.view), |name| body_is_drawn(drawn, &path, name)).map_err(named)?;
                }
            }
            (Slot::Face(face), PickParam::Face(p)) => *face = doc.face_reference(model, p, &face.path).map_err(named)?,
            (Slot::Centre(centre), PickParam::Centre(p)) => centre.put(s.drawing(cmd)?, cmd, p)?,
            (Slot::Centre(_), _) => return Err(bad(cmd, CENTRE_REFERENCE)),
            // An axis is named by its face, and stays an axis; an edge stays an edge.
            (Slot::Arm(arm), PickParam::Edge(p)) if matches!(arm, AngleArm::Edge(_)) => {
                let path = arm.reference().path().to_vec();
                *arm = AngleArm::Edge(doc.edge_reference(model, p, &path).map_err(named)?);
            }
            (Slot::Arm(arm), PickParam::Face(p)) if matches!(arm, AngleArm::Axis(_)) => {
                let line = LinePick::Axis { pick: p.clone(), path: arm.reference().path().to_vec() };
                *arm = doc.line_reference(model, &line).map(AngleArm::from).map_err(named)?;
            }
            (Slot::Arm(AngleArm::Edge(_)), _) => return Err(bad(cmd, "this reference is an edge: give {edge: …}")),
            (Slot::Arm(AngleArm::Axis(_)), _) => return Err(bad(cmd, "this reference is an axis: give {face: …}, a face of the cylinder or cone")),
            (Slot::Edge(_), _) => return Err(bad(cmd, "this reference is an edge: give {edge: …}")),
            (Slot::Point(_), _) => return Err(bad(cmd, "this reference is a corner: give {corner: …}")),
            (Slot::Face(_), _) => return Err(bad(cmd, "this reference is a face: give {face: …}")),
        }
        Ok(())
    }
}

/// Repairs a reference of the open drawing as `cmd`, the user's own pick for one whose record reads
/// `now` lost or ambiguous: one that reads is changed by an edit (or a new one), and a suppressed or
/// failed one comes back by itself. `put` finds the reference on a copy of the drawing, puts the
/// pick in ([`Slot::take`]) and may read the copy; the copy is kept as one undo step. The record's
/// id, view, place and settings stay. Balloons are repaired through it too.
pub(super) fn repair_reference(s: &mut Session, cmd: &str, now: Status, put: impl FnOnce(&Session, &mut Drawing) -> Result<()>) -> Result<()> {
    if !matches!(now, Status::Lost(..) | Status::Ambiguous(_)) {
        let word = status_words(now).0;
        return Err(bad(cmd, format!("it reads {word}: only a lost or ambiguous reference is repaired (to point at something else, add a new one)")));
    }
    let mut copy = Drawing::clone(s.drawing(cmd)?);
    put(&*s, &mut copy)?;
    s.edit_drawing(cmd, |d| {
        *d = copy;
        Ok(())
    })
}

/// The reference of `kind` that `slot` names: a linear dimension's corners `a` and `b`, a length's
/// or a radial one's `edge`, an angle's lines `a` and `b`, a chain's points by number, a set's `origin`
/// and its targets by number, a cylinder's,
/// a sphere's or a cone's `face`, the faces `a` and `b` of silhouettes (each keeps its side) or of faces,
/// a pitch circle's dimension's `circle`, and the ends `a` and `b` of a dimension between centres or
/// the lines `a` and `b` of an angle between centre lines: a centre annotation there is a
/// [`Slot::Centre`], a model one a model slot.
fn slot(kind: &mut DimensionKind, slot: SlotParam) -> Result<Slot<'_>> {
    let fits = slots(kind);
    let found = match kind {
        DimensionKind::Linear { a, b, .. } => a_or_b(slot, a, b).map(Slot::Point),
        DimensionKind::Length { edge, .. } | DimensionKind::Radial { edge, .. } => (slot == SlotParam::Edge).then_some(Slot::Edge(edge)),
        DimensionKind::Angle { a, b, .. } => a_or_b(slot, a, b).map(Slot::Arm),
        DimensionKind::Chain { points, .. } => match slot {
            SlotParam::Point(k) => points.get_mut(k).map(point_slot),
            _ => None,
        },
        DimensionKind::Baseline { origin, targets, .. } | DimensionKind::Ordinate { origin, targets, .. } => match slot {
            SlotParam::Origin => Some(point_slot(origin)),
            SlotParam::Point(k) => targets.get_mut(k).map(point_slot),
            _ => None,
        },
        DimensionKind::Cylinder { face } | DimensionKind::Sphere { face } | DimensionKind::Cone { face } | DimensionKind::Torus { face } => {
            (slot == SlotParam::Face).then_some(Slot::Face(face))
        }
        DimensionKind::Silhouettes { a, b, .. } => a_or_b(slot, &mut a.face, &mut b.face).map(Slot::Face),
        DimensionKind::Faces { a, b, .. } => a_or_b(slot, a, b).map(Slot::Face),
        DimensionKind::Pitch { circle, .. } => (slot == SlotParam::Circle).then_some(Slot::Centre(CentreSlot::Circle(circle))),
        DimensionKind::Centres { a, b, .. } => a_or_b(slot, a, b).map(|end| match end {
            CentreEnd::Point(point) => Slot::Point(point),
            CentreEnd::Edge(edge) => Slot::Edge(edge),
            end => Slot::Centre(CentreSlot::End(end)),
        }),
        DimensionKind::CentreAngle { a, b, .. } => a_or_b(slot, a, b).map(|line| match line {
            AngleLine::Edge(edge) => Slot::Edge(edge),
            line => Slot::Centre(CentreSlot::Line(line)),
        }),
        // A flat's places are found again by where they lie, never repaired by a pick.
        DimensionKind::FlatDistance { .. } | DimensionKind::FlatLength { .. } | DimensionKind::FlatRadial { .. } => None,
    };
    found.ok_or_else(|| bad(REPAIR, format!("this dimension's slots are {fits}")))
}

/// A chain's point or a set's origin or target as a slot: a centre point's is a centre slot.
fn point_slot(point: &mut ModelPoint) -> Slot<'_> {
    if matches!(point, ModelPoint::Centre(_)) { Slot::Centre(CentreSlot::Point(point)) } else { Slot::Point(point) }
}

/// `a` for slot `a`, `b` for slot `b`, and nothing for any other.
fn a_or_b<'a, T>(slot: SlotParam, a: &'a mut T, b: &'a mut T) -> Option<&'a mut T> {
    match slot {
        SlotParam::A => Some(a),
        SlotParam::B => Some(b),
        _ => None,
    }
}

/// The slots a dimension of `kind` has, for a message.
fn slots(kind: &DimensionKind) -> String {
    match kind {
        DimensionKind::Linear { .. } => "`a` and `b`, its corners".into(),
        DimensionKind::Length { .. } | DimensionKind::Radial { .. } => "`edge`".into(),
        DimensionKind::Angle { .. } => "`a` and `b`, its lines".into(),
        DimensionKind::Chain { points, .. } => format!("its points, 0 to {}", points.len().saturating_sub(1)),
        DimensionKind::Baseline { targets, .. } | DimensionKind::Ordinate { targets, .. } => {
            format!("`origin`, and its targets, 0 to {}", targets.len().saturating_sub(1))
        }
        DimensionKind::Cylinder { .. } | DimensionKind::Sphere { .. } | DimensionKind::Cone { .. } | DimensionKind::Torus { .. } => "`face`".into(),
        DimensionKind::Silhouettes { .. } | DimensionKind::Faces { .. } => "`a` and `b`, its faces".into(),
        DimensionKind::Pitch { .. } => "`circle`, its pitch circle".into(),
        DimensionKind::Centres { .. } => "`a` and `b`, its ends".into(),
        DimensionKind::CentreAngle { .. } => "`a` and `b`, its lines".into(),
        DimensionKind::FlatDistance { .. } | DimensionKind::FlatLength { .. } | DimensionKind::FlatRadial { .. } => {
            "none: a flat pattern dimension finds its places by where they lie on the flat; add a new one instead".into()
        }
    }
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let request: EditParams = crate::schema::read(EDIT, p)?;
    let id = request.dimension.0;
    let set = &request.set;
    let drag = drag_asked(set)?;
    let tolerance = match &set.tolerance {
        None => None,
        Some(None) => Some(None),
        Some(Some(tol)) => {
            let record = s.drawing(EDIT)?;
            let kind = &record.dimension(id).ok_or_else(|| no_dimension(EDIT, id))?.kind;
            let units = s.doc.drawing_units(record).to_string();
            Some(Some(convert_tolerance(tol.clone(), kind, &units, EDIT)?))
        }
    };
    let targets = match &set.targets {
        None => None,
        Some(targets) => {
            // A set's targets change what it measures. Their numbers and their count are checked
            // first, so a refused edit looks nothing up; then the added ones are named as add names
            // them.
            let (view, kept) = {
                let record = s.drawing(EDIT)?;
                let dimension = record.dimension(id).ok_or_else(|| no_dimension(EDIT, id))?;
                let kind = &dimension.kind;
                let Some(kind_of_set) = kind.set() else { return Err(bad(EDIT, "`targets` is a set's")) };
                let kept =
                    kept_by_number(targets_of(kind), &targets.remove, targets.add.len(), |n| check_set_targets(kind_of_set, n)).map_err(|why| {
                        match why {
                            ByNumber::Past { last } => {
                                bad(EDIT, format!("`targets.remove` numbers this set's targets, 0 to {}", last.unwrap_or_default()))
                            }
                            ByNumber::Twice => bad(EDIT, "`targets.remove` names each target once"),
                            ByNumber::Count(why) => bad(EDIT, why.to_string()),
                        }
                    })?;
                (dimension.view, kept)
            };
            // Named as add names them, among the bodies this view draws (#25952). The drawing
            // borrow ended above, so the view can be resolved before the picks borrow `s`.
            let drawn = {
                let record = s.drawing(EDIT)?;
                record.resolve_view(view).ok()
            }
            .map(|resolved| crate::drawing_view::DrawnView::new(s, resolved));
            let name = |p: &SetPointParam| match p {
                SetPointParam::Corner(c) => s
                    .doc
                    .corner_reference_on(&s.model, &c.pick, &c.path, drawn.as_ref().map(|d| &d.view), |body| {
                        body_is_drawn(drawn.as_ref(), &c.path, body)
                    })
                    .map_err(|why| bad(EDIT, why.to_string())),
                SetPointParam::Centre(pick) => centre_point(s.drawing(EDIT)?, Some(view), pick, EDIT),
            };
            let added = targets.add.iter().map(name).collect::<Result<Vec<_>>>()?;
            Some(kept.into_iter().chain(added).collect::<Vec<_>>())
        }
    };
    // On a staged copy first: a set's new targets are read before they are kept, as add reads a new
    // dimension, where its view draws its parts (#13048); a drag places the dimension as the rest of
    // the edit leaves it.
    let mut placed = None;
    let drawing = s.drawing(EDIT)?;
    let view = drawing.dimension(id).ok_or_else(|| no_dimension(EDIT, id))?.view;
    let broken = drawing.view(view).is_some_and(|view| view.breaks.is_some());
    if targets.is_some() || drag.is_some() || broken {
        let mut staged = Drawing::clone(s.drawing(EDIT)?);
        change(&mut staged, id, set, targets.clone(), None, tolerance.clone())?;
        if targets.is_some() {
            let dimension = staged.dimension(id).ok_or_else(|| no_dimension(EDIT, id))?;
            check_drawn(s, &staged, dimension.view, dimension.kind.references(), EDIT)?;
            let read = crate::drawing_view::ViewSessions::new(s)
                .read_on(&staged, &[(id, dimension.view)], solidcraft_doc::Document::resolve_dimensions)
                .map_err(|e| bad(EDIT, e.to_string()))?;
            // New targets read as add reads them: a lost one would take the set's value away.
            if let Some(Status::Unmeasurable(why) | Status::Lost(why, _)) = read.first().map(|r| &r.status) {
                return Err(bad(EDIT, why.clone()));
            }
        }
        // Baseline/ordinate targets are unsupported on broken views. Keep their existing
        // validation separate from the exact anchor check for a broken linear dimension.
        if broken {
            let dimension = staged.dimension(id).ok_or_else(|| no_dimension(EDIT, id))?;
            let read = crate::drawing_view::ViewSessions::new(s)
                .read_on(&staged, &[(id, dimension.view)], solidcraft_doc::Document::resolve_dimensions)
                .map_err(|e| bad(EDIT, e.to_string()))?;
            if let Some(resolved) = read.first() {
                super::drawing_break::check_dimension_anchors(&staged, dimension, resolved, EDIT)?;
            }
        }
        if let Some(drag) = drag {
            placed = Some(drag_on_sheet(s, &staged, id, drag, EDIT)?);
        }
    }
    let changed = s.edit_drawing(EDIT, |d| change(d, id, set, targets, placed, tolerance))?;
    let reply = EditResult { dimension: ids::encode(id), changed, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// Converts `param` from `units` (or degrees for an angle) into internal units and validates it for
/// `kind`.
fn convert_tolerance(param: ToleranceParam, kind: &DimensionKind, units: &str, cmd: &str) -> Result<DimensionTolerance> {
    if matches!(kind, DimensionKind::Chain { .. }) {
        return Err(bad(cmd, "a chain shows its members' numbers, never a tolerance"));
    }
    if kind.set().is_some() {
        return Err(bad(cmd, "a set shows each target's number, never a tolerance"));
    }
    let is_angle = kind.is_angle();
    let tol = tolerance_in(param, is_angle, units);
    tol.validate(is_angle).map_err(|why| bad(cmd, why))?;
    Ok(tol)
}

/// `param` from `units` (or degrees for an angle) in internal units (mm, or radians): the one
/// reading of a tolerance a drawing dimension and a sketch dimension share.
pub(super) fn tolerance_in(param: ToleranceParam, is_angle: bool, units: &str) -> DimensionTolerance {
    let to_internal = |v: f64| if is_angle { v.to_radians() } else { v / unit_scale(units).0 };
    match param {
        ToleranceParam::PlusMinus(p) => DimensionTolerance::PlusMinus { plus: to_internal(p.plus), minus: to_internal(p.minus) },
        ToleranceParam::Limits(l) => DimensionTolerance::Limits { upper: to_internal(l.upper), lower: to_internal(l.lower) },
        ToleranceParam::Fit(f) => DimensionTolerance::Fit { fit: f.fit },
    }
}

/// The drag `set` asks for, if any: one point, given without the `offset_mm` and `text` it sets.
fn drag_asked(set: &DimensionSet) -> Result<Option<Drag>> {
    let drag = match (set.text_to_mm, set.line_through_mm) {
        (Some(_), Some(_)) => return Err(bad(EDIT, "`text_to_mm` and `line_through_mm` are a drag each: give one")),
        (Some(to), None) => Drag::Text(to.0),
        (None, Some(through)) => Drag::Line(through.0),
        (None, None) => return Ok(None),
    };
    if set.offset_mm.is_some() || set.text.is_some() {
        return Err(bad(EDIT, "a drag sets `offset_mm` and `text` itself: give the drag or them"));
    }
    Ok(Some(drag))
}

/// The offset and text place that put dimension `id` of `d` where `drag`, a point of its sheet, puts it
/// ([`dragged`]): read on the session its view draws from and laid out through its view's frame, as
/// inspect's layout and the sheet are. Refused in their words when its view isn't drawn or it has no
/// place there, and when the drag can't place it.
fn drag_on_sheet(s: &Session, d: &Drawing, id: u64, drag: Drag, cmd: &str) -> Result<(f64, TextPlace)> {
    let dimension = d.dimension(id).ok_or_else(|| no_dimension(cmd, id))?;
    let read = crate::drawing_view::ViewSessions::new(s)
        .read_on(d, &[(id, dimension.view)], solidcraft_doc::Document::resolve_dimensions)
        .map_err(|e| bad(cmd, e.to_string()))?;
    let r = read.into_iter().next().ok_or_else(|| bad(cmd, format!("dimension {} wasn't read", ids::encode(id))))?;
    let on = crate::drawing_view::view_on_sheet(s, d, dimension.view, dimension.kind.flat_body().is_none(), cmd).map_err(|why| bad(cmd, why))?;
    let lettering = PaperFonts::new(&d.font, &d.language, false);
    // What an ordinate set's leaders stand off, as its layout reads it.
    let drawn =
        if matches!(dimension.kind, DimensionKind::Ordinate { .. }) { crate::drawing_scene::view_shape_now(s, d, dimension.view) } else { None };
    let shape = crate::drawing_scene::ShapeNow::shape(drawn.as_ref());
    let text_height_mm = crate::drawing_dimension_paper::text_height_mm(d, dimension);
    dragged(
        dimension,
        &r,
        &on.frame,
        on.rotation,
        on.breaks.as_ref(),
        TextDirection::of(d),
        &lettering,
        shape,
        drag.seen_from(on.centre),
        text_height_mm,
    )
    .map_err(|why| {
        let words = match why {
            NotDragged::NoPlace => NO_PLACE,
            NotDragged::MemberTexts => "a chain's or a set's texts sit on their members: drag its line",
            NotDragged::BetweenEnds => "the dimension line cannot be placed between the measured ends. Place it past an end.",
            NotDragged::WithinSet => "a set's lines stand outside what it measures: drag past its outermost point on one side",
            NotDragged::TextWaits => TEXT_WAITS,
        };
        bad(cmd, words)
    })
}

/// A new radial dimension's default from its arc as read (its centre, start and middle): a diameter
/// for a whole circle or an arc of half a turn or more, as a hole's rim is (the kernel makes it of
/// two halves), else a radius.
fn diameter_by_default(points: &[Vec3]) -> bool {
    let [centre, start, middle, ..] = points else { return false };
    let (from, to) = (*start - *centre, *middle - *centre);
    // The middle is half the arc's turn from its start: a quarter turn or more away.
    from.dot(to) <= from.dot(from) * 1e-9
}

/// A new linear, length or chain dimension's side, as its offset's sign, from its points as read
/// (a chain's first and last): away from the material beside its line's middle, so it clears what
/// it measures. Beside means half a paper millimetre either way across the line in the view's
/// plane, at the depth of what it measures, asked of each shown body's B-rep exactly (inside or on
/// its boundary is material). With material on both sides or neither, away from the middle of the
/// view's model box; on that middle (a centre line, a symmetric pair) the fixed rule is +1, above
/// or to the left ([`LineCoords::forward`]).
fn side_by_default(s: &Session, drawing: &Drawing, view: u64, direction: LinearDirection, points: &[Vec3]) -> f64 {
    let copy = (!s.pending_moves.is_empty()).then(|| crate::drawing_scene::designed(s));
    let s = copy.as_ref().unwrap_or(s);
    let Ok(resolved) = crate::drawing_view::drawn_view(s, drawing, view) else { return 1.0 };
    let all = crate::drawing_view::shown_by(&mut crate::drawing_view::ViewSessions::new(s), &resolved);
    let Ok((shown, extents)) = crate::drawing_view::measured(&all, &resolved) else { return 1.0 };
    let basis = resolved.basis;
    let (Some(first), Some(last)) = (points.first(), points.last()) else { return 1.0 };
    let (a, b) = (basis.to_local(*first), basis.to_local(*last));
    // The plane's directions are paper's: a view's paper map only scales and shifts.
    let Some(n) = LineCoords::forward(direction, b - a).map(|coords| coords.normal) else { return 1.0 };
    let middle = (a + b) * 0.5;
    let beside = (basis.x * n.x + basis.y * n.y) * (LOOK_PAST_MM / resolved.scale.value.factor());
    let at = (*first + *last) * 0.5;
    let material = |p: Vec3| {
        let class = |body: &solidcraft_doc::ModelBody| body.body.classify_point(p).is_ok_and(|c| c != solidcraft_kernel::PointClass::Outside);
        shown.bodies.iter().filter_map(|b| shown.body(b)).any(class)
    };
    match (material(at + beside), material(at - beside)) {
        (true, false) => -1.0,
        (false, true) => 1.0,
        _ => {
            let from_centre = (middle - extents.model.center()).dot(n);
            if from_centre < -ON_CENTRE_MM { -1.0 } else { 1.0 }
        }
    }
}

/// A new flat pattern dimension's offset on view `view`: its line [`DEFAULT_OFFSET_MM`] past the
/// flat's outline on the side the measured places are nearer, so it never lies across the flat. None
/// where the view or its flat can't be read.
fn outside_the_flat(s: &Session, drawing: &Drawing, view: u64, direction: LinearDirection, points: &[Vec3]) -> Option<f64> {
    let resolved = crate::drawing_view::drawn_view(s, drawing, view).ok()?;
    let (_, flat) = flat_of_view(s, drawing, view).ok()?;
    let basis = resolved.basis;
    let (a, b) = (basis.to_local(*points.first()?), basis.to_local(*points.last()?));
    let n = LineCoords::forward(direction, b - a)?.normal;
    let ends: Vec<Vec2> = flat.edges.iter().flat_map(|e| [e.a, e.b]).map(|p| basis.to_local(p.extend(0.0))).collect();
    let [low, high] = cad_geom::vec_geom::reach_from_middle(&ends, a, b, n)?;
    // The view's paper only scales and shifts its own axes.
    let factor = resolved.scale.value.factor();
    Some(if high <= -low { high * factor + DEFAULT_OFFSET_MM } else { low * factor - DEFAULT_OFFSET_MM })
}

/// `set` made on dimension `id` of `d`, `targets` being a set's whole new list of targets when it
/// changes them (counted and named by `edit`, before this), with a drag's offset and text place when
/// `placed`: the fields it changes, by name.
fn change(
    d: &mut Drawing,
    id: u64,
    set: &DimensionSet,
    mut targets: Option<Vec<ModelPoint>>,
    placed: Option<(f64, TextPlace)>,
    tolerance: Option<Option<DimensionTolerance>>,
) -> Result<Vec<String>> {
    let at = d.dimension_index(id).ok_or_else(|| no_dimension(EDIT, id))?;
    let drawings_format = d.length_format;
    let Some(dimension) = d.dimensions.get_mut(at).map(Arc::make_mut) else { return Ok(Vec::new()) };
    let before = dimension.clone();
    // Its own length format (#27833): `null` follows the drawing again; otherwise read as
    // `drawing.set` reads the drawing's, from the format it writes in now.
    match (&set.length_format, set.fraction_denominator) {
        (None, None) => {}
        (Some(None), Some(_)) => return Err(bad(EDIT, "fraction_denominator goes with length_format fractional_inch")),
        (Some(None), None) => dimension.length_format = None,
        (given, denominator) => {
            let now = dimension.length_format.unwrap_or(drawings_format);
            let format = given.as_ref().and_then(|format| format.as_deref());
            dimension.length_format = Some(super::drawing::length_format(EDIT, now, format, denominator)?);
        }
    }
    if let Some(offset) = set.offset_mm {
        dimension.offset_mm = offset;
    }
    if let Some(text) = set.text {
        dimension.text = text;
    }
    if let Some((offset, text)) = placed {
        dimension.offset_mm = offset;
        dimension.text = text;
    }
    if let Some(decimals) = set.decimals {
        dimension.decimals = decimals;
    }
    if let Some(text) = &set.override_text {
        dimension.override_text = text.clone();
    }
    if let Some(height) = set.text_height {
        dimension.text_height = height;
    }
    if let Some(tol) = tolerance {
        dimension.tolerance = tol;
    }
    if let Some(role) = set.role {
        dimension.role = role.role();
    }
    if let Some(style) = set.first_end {
        dimension.first_end = style.map(|style| style.0);
    }
    if let Some(style) = set.second_end {
        dimension.second_end = style.map(|style| style.0);
    }
    // A pitch circle's dimension is radial too: its circle's radius or diameter.
    if set.diameter.is_some()
        && !matches!(dimension.kind, DimensionKind::Radial { .. } | DimensionKind::Pitch { .. } | DimensionKind::FlatRadial { .. })
    {
        return Err(bad(EDIT, "`diameter` is a radial dimension's"));
    }
    match &mut dimension.kind {
        DimensionKind::Linear { direction, reading, .. } | DimensionKind::Length { direction, reading, .. } => {
            if set.other_side.is_some() {
                return Err(bad(EDIT, "`other_side` is an angle's"));
            }
            *direction = set.direction.unwrap_or(*direction);
            *reading = set.reading.unwrap_or(*reading);
        }
        DimensionKind::Centres { a, b, direction, reading } => {
            if set.other_side.is_some() {
                return Err(bad(EDIT, "`other_side` is an angle's"));
            }
            let (to, read) = (set.direction.unwrap_or(*direction), set.reading.unwrap_or(*reading));
            check_centres(a, b, to, read).map_err(|why| bad(EDIT, why.to_string()))?;
            (*direction, *reading) = (to, read);
        }
        DimensionKind::Angle { reading, other_side, .. } | DimensionKind::CentreAngle { reading, other_side, .. } => {
            if set.direction.is_some() {
                return Err(bad(EDIT, "an angle has no `direction`: it measures between its lines"));
            }
            *reading = set.reading.unwrap_or(*reading);
            *other_side = set.other_side.unwrap_or(*other_side);
        }
        DimensionKind::Radial { diameter, .. } => {
            if set.direction.is_some() || set.reading.is_some() || set.other_side.is_some() {
                return Err(bad(EDIT, "a radial dimension has only `diameter`: it reads its circle as the view sees it face on"));
            }
            *diameter = set.diameter.unwrap_or(*diameter);
        }
        DimensionKind::Pitch { diameter, .. } => {
            if set.direction.is_some() || set.reading.is_some() || set.other_side.is_some() {
                return Err(bad(EDIT, "a pitch circle's dimension has only `diameter`: it reads the circle as its view draws it"));
            }
            *diameter = set.diameter.unwrap_or(*diameter);
        }
        DimensionKind::Chain { direction, .. } => {
            if set.reading.is_some() || set.other_side.is_some() {
                return Err(bad(EDIT, "a chain has only `direction`: it reads as the view shows it"));
            }
            *direction = set.direction.unwrap_or(*direction);
        }
        DimensionKind::Baseline { targets: now, direction, .. } | DimensionKind::Ordinate { targets: now, direction, .. } => {
            if set.reading.is_some() || set.other_side.is_some() {
                return Err(bad(EDIT, "a set has only `direction` and `targets`: it reads as the view shows it"));
            }
            *direction = set.direction.unwrap_or(*direction);
            if let Some(new) = targets.take() {
                *now = new;
            }
        }
        DimensionKind::Silhouettes { direction, .. } => {
            if set.reading.is_some() || set.other_side.is_some() {
                return Err(bad(EDIT, "a dimension between silhouettes has only `direction`: it reads as the view shows them"));
            }
            *direction = set.direction.unwrap_or(*direction);
        }
        DimensionKind::Faces { direction, .. } => {
            if set.reading.is_some() || set.other_side.is_some() {
                return Err(bad(EDIT, "a dimension between faces has only `direction`: it reads as the view shows them"));
            }
            *direction = set.direction.unwrap_or(*direction);
        }
        DimensionKind::FlatDistance { direction, .. } | DimensionKind::FlatLength { direction, .. } => {
            if set.reading.is_some() || set.other_side.is_some() {
                return Err(bad(EDIT, "a flat pattern dimension has only `direction`: a flat is read as it lies"));
            }
            *direction = set.direction.unwrap_or(*direction);
        }
        DimensionKind::FlatRadial { diameter, .. } => {
            if set.direction.is_some() || set.reading.is_some() || set.other_side.is_some() {
                return Err(bad(EDIT, "a cut-out's radius or diameter has only `diameter`"));
            }
            *diameter = set.diameter.unwrap_or(*diameter);
        }
        DimensionKind::Cylinder { .. } => {
            if set.direction.is_some() || set.reading.is_some() || set.other_side.is_some() {
                return Err(bad(EDIT, "a cylinder's diameter has no direction, reading or side: it reads between its silhouettes"));
            }
        }
        DimensionKind::Sphere { .. } => {
            if set.direction.is_some() || set.reading.is_some() || set.other_side.is_some() {
                return Err(bad(EDIT, "a sphere's size has no direction, reading or side: it reads on its outline in the view"));
            }
        }
        DimensionKind::Torus { .. } => {
            if set.direction.is_some() || set.reading.is_some() || set.other_side.is_some() {
                return Err(bad(EDIT, "a rounded edge's radius has no direction, reading or side: it reads on its outline in the view"));
            }
        }
        DimensionKind::Cone { .. } => {
            if set.direction.is_some() || set.reading.is_some() || set.other_side.is_some() {
                return Err(bad(EDIT, "a cone's angle has no direction, reading or side: it reads between its silhouettes"));
            }
        }
    }
    Ok(changed_fields(&before, dimension))
}

/// The direction, reading, side and diameter of a dimension's kind, where it has them.
fn kind_settings(kind: &DimensionKind) -> (Option<LinearDirection>, Option<Reading>, bool, bool) {
    match kind {
        DimensionKind::Linear { direction, reading, .. }
        | DimensionKind::Length { direction, reading, .. }
        | DimensionKind::Centres { direction, reading, .. } => (Some(*direction), Some(*reading), false, false),
        DimensionKind::Angle { reading, other_side, .. } | DimensionKind::CentreAngle { reading, other_side, .. } => {
            (None, Some(*reading), *other_side, false)
        }
        DimensionKind::Radial { diameter, .. } | DimensionKind::Pitch { diameter, .. } => (None, None, false, *diameter),
        DimensionKind::Chain { direction, .. }
        | DimensionKind::Baseline { direction, .. }
        | DimensionKind::Ordinate { direction, .. }
        | DimensionKind::Silhouettes { direction, .. }
        | DimensionKind::Faces { direction, .. }
        | DimensionKind::FlatDistance { direction, .. }
        | DimensionKind::FlatLength { direction, .. } => (Some(*direction), None, false, false),
        DimensionKind::FlatRadial { diameter, .. } => (None, None, false, *diameter),
        DimensionKind::Cylinder { .. } | DimensionKind::Sphere { .. } | DimensionKind::Cone { .. } | DimensionKind::Torus { .. } => {
            (None, None, false, false)
        }
    }
}

/// The offset and text place that move dimension `id` of `d`'s text by `by` on paper: from where its
/// text's centre is now, as inspect lays it out, by the drag that `drawing.dimension.edit`'s
/// `text_to_mm` is ([`drag_on_sheet`]). Refused in the drag's words where it can't go, such as a
/// chain's texts, which sit on its members.
pub(super) fn text_moved(s: &Session, d: &Drawing, id: u64, by: Vec2, cmd: &str) -> Result<(f64, TextPlace)> {
    let dimension = d.dimension(id).ok_or_else(|| no_dimension(cmd, id))?;
    let read = crate::drawing_view::ViewSessions::new(s)
        .read_on(d, &[(id, dimension.view)], solidcraft_doc::Document::resolve_dimensions)
        .map_err(|e| bad(cmd, e.to_string()))?;
    let r = read.into_iter().next().ok_or_else(|| bad(cmd, format!("dimension {} wasn't read", ids::encode(id))))?;
    let (paper, centre, _) = alone_on_sheet(s, d, dimension, &r).map_err(|why| bad(cmd, why.unwrap_or_else(|| NO_PLACE.to_owned())))?;
    let corners = paper.layout.text_boxes.first().ok_or_else(|| bad(cmd, "its text has no box on the sheet to move"))?;
    let text = corners.iter().fold(Vec2::ZERO, |sum, p| sum + *p) * 0.25 + centre;
    drag_on_sheet(s, d, id, Drag::Text(text + by), cmd)
}

/// Dimension `id` of `d` given `offset` and `text`, as a drag places them.
pub(super) fn place_text(d: &mut Drawing, id: u64, (offset, text): (f64, TextPlace)) {
    if let Some(dimension) = d.dimension_index(id).and_then(|at| d.dimensions.get_mut(at)).map(Arc::make_mut) {
        dimension.offset_mm = offset;
        dimension.text = text;
    }
}

/// `cmd`'s error for a dimension `id` the open drawing doesn't have.
fn no_dimension(cmd: &str, id: u64) -> EngineError {
    bad(cmd, format!("the drawing has no dimension {}", ids::encode(id)))
}

/// A set's targets; none for other kinds.
fn targets_of(kind: &DimensionKind) -> &[ModelPoint] {
    match kind {
        DimensionKind::Baseline { targets, .. } | DimensionKind::Ordinate { targets, .. } => targets,
        _ => &[],
    }
}

/// The names of the fields that differ between `a` and `b`, two states of one dimension.
fn changed_fields(a: &Dimension, b: &Dimension) -> Vec<String> {
    let (x, y) = (kind_settings(&a.kind), kind_settings(&b.kind));
    let fields = [
        ("offset_mm", a.offset_mm != b.offset_mm),
        ("text", a.text != b.text),
        ("decimals", a.decimals != b.decimals),
        ("override_text", a.override_text != b.override_text),
        ("text_height", a.text_height != b.text_height),
        ("length_format", a.length_format != b.length_format),
        ("tolerance", a.tolerance != b.tolerance),
        ("role", a.role != b.role),
        ("first_end", a.first_end != b.first_end),
        ("second_end", a.second_end != b.second_end),
        ("direction", x.0 != y.0),
        ("reading", x.1 != y.1),
        ("other_side", x.2 != y.2),
        ("diameter", x.3 != y.3),
        ("targets", targets_of(&a.kind) != targets_of(&b.kind)),
    ];
    fields.into_iter().filter(|(_, changed)| *changed).map(|(name, _)| name.to_string()).collect()
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let request: InspectParams = crate::schema::read(INSPECT, p)?;
    answer(s, INSPECT, request.dimension.0)
}

/// Dimension `id` of the open drawing as the model has it now. A value read is kept as its last
/// good one ([`Session::dimension_values`]); with none this session, the file's is its last good one.
fn answer(s: &mut Session, cmd: &str, id: u64) -> Result<Value> {
    let d = s.drawing(cmd)?.clone();
    let dimension = d.dimension(id).ok_or_else(|| no_dimension(cmd, id))?;
    let resolved = crate::drawing_view::ViewSessions::new(s)
        .read_on(&d, &[(id, dimension.view)], solidcraft_doc::Document::resolve_dimensions)
        .map_err(|e| bad(cmd, e.to_string()))?;
    let r = resolved.into_iter().next().ok_or_else(|| bad(cmd, format!("dimension {} wasn't read", ids::encode(id))))?;
    let last_good = match r.measured {
        Some(m) => {
            s.dimension_values.insert((d.id, id), m.value);
            None
        }
        None => s.dimension_values.get(&(d.id, id)).copied().or(dimension.last_good),
    };
    // Before `status_words` takes the status: the layout reads the whole reading.
    let (layout, layout_why) = layout_on_sheet(s, &d, dimension, &r);
    let mut warnings = drawn_warning(s, &d, dimension.view, dimension.kind.references());
    warnings.extend(short_edge_warning(s, &d, dimension, &r));
    warnings.extend(r.warnings.iter().cloned());
    let (status, why, candidates) = status_words(r.status);
    let angle = dimension.kind.is_angle();
    let shown = |value: f64| if angle { value.to_degrees() } else { value };
    let [first_end, second_end] = d.dimension_ends(dimension);
    let reply = DimensionResult {
        dimension: ids::encode(id),
        view: ids::encode(dimension.view),
        record: serde_json::to_value(dimension).map_err(|e| EngineError::Other(e.to_string()))?,
        first_end,
        second_end,
        status: status.to_string(),
        why,
        value: r.measured.map(|m| shown(m.value)),
        foreshortened: r.measured.map(|m| m.foreshortened),
        text: r.text,
        measured_text: r.number,
        members: r.members.into_iter().map(|m| MemberResult { value: m.measured.value, text: m.text }).collect(),
        last_good: last_good.map(shown),
        exact: r.exact,
        candidates,
        layout,
        layout_why,
        warnings,
        dry_run: false,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// A message when a length dimension reads less than its body reaches the same way: its edge stops
/// where a rounded or chamfered corner begins, so it isn't the part's width or height. The body's
/// reach is read from its exact box ([`solidcraft_doc::Document::body_extent_along`]).
fn short_edge_warning(s: &mut Session, d: &Drawing, dimension: &Dimension, r: &Resolved) -> Option<String> {
    let DimensionKind::Length { edge, direction, .. } = &dimension.kind else { return None };
    let value = r.measured?.value;
    let basis = d.resolve_view(dimension.view).ok()?.basis;
    let axis = match direction {
        LinearDirection::Horizontal => basis.x,
        LinearDirection::Vertical => basis.y,
        LinearDirection::Along(v) => (basis.x * v.x + basis.y * v.y).normalized()?,
        LinearDirection::Aligned => {
            let [a, b] = [*r.points.first()?, *r.points.get(1)?];
            let run = b - a;
            (basis.x * run.dot(basis.x) + basis.y * run.dot(basis.y)).normalized()?
        }
    };
    let mut sessions = crate::drawing_view::ViewSessions::new(s);
    let from = sessions.of_view(d, dimension.view);
    let reach = from.doc.body_extent_along(&from.model, &edge.body, &edge.path, axis)?;
    (reach > value + EDGE_SHORT_MM).then(|| {
        format!(
            "this edge reads {value:.2} mm but body `{}` reaches {reach:.2} mm the same way: the edge stops where a corner is rounded or chamfered. \
             For the part's overall size add `kind: {{overall: {{body: \"{}\", direction: horizontal or vertical}}}}`",
            edge.body, edge.body
        )
    })
}

/// How much longer than a length dimension's edge its body must reach for [`short_edge_warning`].
const EDGE_SHORT_MM: f64 = 1e-3;

/// Why a dimension has no layout, and its text isn't dragged, while the search for a font to fall back
/// to runs: the search is never waited for here, as add and its dry run run on the window thread.
const TEXT_WAITS: &str = "its text waits for a font to fall back to; drawing.scene draws it when one is found";

/// Where `dimension` of `d`, read as `r`, sits on its view's sheet now, as the sheet draws it: laid out
/// through its view's frame ([`paper_group`]), then moved to the view's centre. Or none, with why when
/// its status doesn't say it, in the sheet's words: its view isn't drawn (a style it can't draw yet,
/// or nothing to measure), has no place for what it measures, or its group alone fails the paper
/// scene's checks; or its text still waits for a font ([`TEXT_WAITS`]). A text that can't be set has
/// no box, and says why. It reads the model as it is evaluated and draws no view's lines, so a view
/// whose lines fail still answers.
fn layout_on_sheet(s: &Session, d: &Drawing, dimension: &Dimension, r: &Resolved) -> (Option<DimensionLayoutResult>, Option<String>) {
    let (paper, centre) = match alone_on_sheet(s, d, dimension, r) {
        Ok((paper, centre, _)) => (paper, centre),
        Err(why) => return (None, why),
    };
    // Each point plus the centre, as the sheet moves the group, so the two are the same numbers.
    let at = |p: &Vec2| {
        let p = *p + centre;
        [p.x, p.y]
    };
    let lines = |role: LineRole| paper.layout.lines.iter().filter(|(of, _)| *of == role).map(|(_, line)| line.iter().map(at).collect()).collect();
    let layout = DimensionLayoutResult {
        extension_lines: lines(LineRole::Extension),
        dimension_lines: lines(LineRole::Dimension),
        arrows: (paper.layout.arrows.iter().zip(&paper.layout.arrow_ends))
            .map(|((tip, dir), end)| ArrowResult { tip: at(tip), points: [dir.x, dir.y], end: Some(*end) })
            .collect(),
        text_boxes: paper.layout.text_boxes.iter().map(|corners| corners.each_ref().map(at)).collect(),
    };
    (Some(layout), paper.why)
}

/// `dimension` of `d`, read as `r`, laid out as the sheet draws it ([`paper_group`]): its group, its
/// view's centre on the sheet, and the dimension alone on its sheet, moved there, as a scene that
/// passes the paper scene's checks. Or why not ([`layout_on_sheet`] says it), none when its status says.
fn alone_on_sheet(
    s: &Session,
    d: &Drawing,
    dimension: &Dimension,
    r: &Resolved,
) -> std::result::Result<(crate::drawing_dimension_paper::OnPaper, Vec2, Scene), Option<String>> {
    // The view draws from where the design places its parts, as the sheet does; a dimension reads the
    // same either way, as it reads the model, not the session's moves.
    let on = crate::drawing_view::view_on_sheet(s, d, dimension.view, dimension.kind.flat_body().is_none(), INSPECT)
        .map_err(|why| Some(why.to_string()))?;
    let centre = on.centre;
    // An ordinate set keeps clear of what its view draws, and a linear dimension to a hole centre
    // starts its extension line past any centre mark or centreline on the view: read only when needed.
    let needs_centre = matches!(dimension.kind, DimensionKind::Linear { .. })
        && (d.view(dimension.view).is_some_and(|v| v.centre_marks.is_some())
            || d.centre_marks.iter().any(|m| m.view == dimension.view)
            || d.centre_lines.iter().any(|l| l.view == dimension.view)
            || d.centre_circles.iter().any(|c| c.view == dimension.view));
    let drawn = if matches!(dimension.kind, DimensionKind::Ordinate { .. }) || needs_centre {
        crate::drawing_scene::view_shape_now(s, d, dimension.view)
    } else {
        None
    };
    let shape = crate::drawing_scene::ShapeNow::shape(drawn.as_ref());
    // Asks for a font to fall back to and doesn't wait: add and its dry run run on the window thread.
    let fonts = PaperFonts::new(&d.font, &d.language, false);
    let text_height_mm = crate::drawing_dimension_paper::text_height_mm(d, dimension);
    let Some(paper) = paper_group(
        dimension,
        r,
        &on.frame,
        on.rotation,
        on.breaks.as_ref(),
        on.line_group,
        d.dimension_ends(dimension),
        TextDirection::of(d),
        &fonts,
        shape,
        text_height_mm,
    ) else {
        return Err((!r.points.is_empty()).then(|| NO_PLACE.to_string()));
    };
    let alone = alone_scene(&paper, centre, on.size).map_err(Some)?;
    Ok((paper, centre, alone))
}

/// `paper` (a dimension's or a note's) alone on a sheet `size` in paper mm, moved to `centre`, as the
/// sheet takes its group: a scene that passes the paper scene's checks, or the sheet's words for why
/// not. None at all while its text waits for a font ([`TEXT_WAITS`]), as a short span's lines depend
/// on its text's width. Inspect's layout is measured as it stands in this scene.
pub(super) fn alone_scene(paper: &crate::drawing_dimension_paper::OnPaper, centre: Vec2, size: Vec2) -> std::result::Result<Scene, String> {
    if paper.pending {
        return Err(TEXT_WAITS.to_string());
    }
    let mut alone = Scene::new(size, vec![moved(&paper.group, centre)]);
    alone.add_fonts(paper.fonts.clone());
    alone.validate().map_err(|e| e.to_string())?;
    Ok(alone)
}

/// The dimension `params` (as `drawing.dimension.add` takes them) would add, alone on its sheet and
/// drawn exactly as the sheet will draw it once placed: the same group, at the same size, from the
/// same layout. Added on a copy of the session, so nothing is added, no id taken and no undo step
/// made. What a Dimension tool previews while the dimension follows the pointer.
pub fn preview_scene(s: &Session, params: &Value) -> Result<Scene> {
    let request: AddParams = crate::schema::read(ADD, params)?;
    let mut copy = s.scratch_for_preview();
    let reply = added(&mut copy, request)?;
    let id = reply["dimension"].as_str().and_then(ids::decode).ok_or_else(|| bad(ADD, "the dimension wasn't added"))?;
    let d = copy.drawing(ADD)?.clone();
    let dimension = d.dimension(id).ok_or_else(|| bad(ADD, "the dimension wasn't added"))?;
    let resolved = crate::drawing_view::ViewSessions::new(&copy)
        .read_on(&d, &[(id, dimension.view)], solidcraft_doc::Document::resolve_dimensions)
        .map_err(|e| bad(ADD, e.to_string()))?;
    let r = resolved.into_iter().next().ok_or_else(|| bad(ADD, "the dimension wasn't read"))?;
    alone_on_sheet(&copy, &d, dimension, &r).map(|(.., scene)| scene).map_err(|why| bad(ADD, why.unwrap_or_else(|| NO_PLACE.to_string())))
}

/// A line a view draws as the outline (silhouette) of a curved face, read for a Dimension tool: the
/// cylinder the face lies on as the view shows it, and which of its two silhouettes the line is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outline {
    seen: SeenCylinder,
    /// The way from the cylinder's axis to the silhouette picked.
    way: Vec3,
}

impl Outline {
    /// Whether the view shows both of the cylinder's silhouettes on the body's faces: a whole
    /// cylinder, whose diameter one outline gives. A fillet's quarter round shows one.
    pub fn whole(&self) -> bool {
        self.seen.on == [true, true]
    }

    /// The sides `drawing.dimension.add`'s `silhouettes` takes for this outline and `other`, an
    /// outline of another cylinder on the same view, as `between_silhouettes` reads them: near is
    /// the silhouette toward the other cylinder's axis across the view. None when the axes are one
    /// line across it; the add says why when the two make no distance otherwise.
    pub fn sides(&self, other: &Outline) -> Option<[SilhouetteSide; 2]> {
        let across = self.seen.way;
        let gap = solidcraft_kernel::direction_cosine((other.seen.cylinder.origin - self.seen.cylinder.origin).into(), across.into())?;
        let toward = if gap > 0.0 {
            across
        } else if gap < 0.0 {
            -across
        } else {
            return None;
        };
        let side = |way: Vec3, toward: Vec3| match solidcraft_kernel::direction_cosine(way.into(), toward.into()) {
            Some(cos) if cos > 0.0 => Some(SilhouetteSide::Near),
            Some(_) => Some(SilhouetteSide::Far),
            None => None,
        };
        Some([side(self.way, toward)?, side(other.way, -toward)?])
    }
}

/// The outline of face `face` (its index among body `body`'s faces, placed through `path`) that view
/// `view` draws through `at_mm`, a point of the sheet in paper mm from its lower-left corner: of the
/// silhouettes of the cylinder the face lies on that lie on the body's faces, the one on that side
/// of the axis, or the only one. None for a face on no cylinder (a cone's), or a view that can't place it.
#[cfg(test)]
fn outline(s: &Session, view: u64, body: &str, face: usize, path: &[u64], at_mm: Vec2) -> Option<Outline> {
    picked_outline(s, view, body, face, path, at_mm)?.outline
}

/// What a picked outline is: the surface its face lies on and, on a cylinder, its [`Outline`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PickedOutline {
    pub round: RoundFace,
    pub outline: Option<Outline>,
    /// The face's two round edges, by their index among the picked body's edges on the placed
    /// design ([`solidcraft_doc::Document::face_round_ends`]): a whole cylinder's rims or a rounded
    /// corner's end arcs, between whose centres the outline's length runs. None unless it has two.
    pub ends: Option<[usize; 2]>,
}

/// The outline of face `face` (its index among body `body`'s faces, placed through `path`) that view
/// `view` draws through `at_mm`, a point of the sheet in paper mm from its lower-left corner. The face
/// is named once, on the placed design, as `drawing.dimension.add` names a picked face, then read on
/// the session its view draws, where the surface it lies on and, on a cylinder, which of its
/// silhouettes on the body's faces the stroke is (the one on `at_mm`'s side of the axis, or the
/// only one) are found. None when the face can't be named or read there (a lost or mesh body), or
/// the view can't be placed.
pub fn picked_outline(s: &Session, view: u64, body: &str, face: usize, path: &[u64], at_mm: Vec2) -> Option<PickedOutline> {
    let d = s.drawing(ADD).ok()?;
    let basis = d.resolve_view(view).ok()?.basis;
    let on = crate::drawing_view::view_on_sheet(s, d, view, true, ADD).ok()?;
    let pick = EdgePick::Index { body: body.to_owned(), index: face };
    let ends = s.doc.face_round_ends(&s.model, &pick, path);
    let face = s.doc.face_reference(&s.model, &pick, path).ok()?;
    let mut sessions = crate::drawing_view::ViewSessions::new(s);
    let from = sessions.of_view(d, view);
    let round = from.doc.face_round(&from.model, &face)?;
    let outline = (round == RoundFace::Cylinder).then(|| cylinder_outline(from, &face, &basis, &on, at_mm)).flatten();
    Some(PickedOutline { round, outline, ends })
}

/// The outline of the cylinder `face` lies on, read on `from`, that the view through `basis`, placed
/// `on` its sheet, draws through `at_mm` ([`picked_outline`]).
fn cylinder_outline(
    from: &Session,
    face: &ModelFace,
    basis: &cad_values::Plane,
    on: &crate::drawing_view::ViewOnSheet,
    at_mm: Vec2,
) -> Option<Outline> {
    let seen = from.doc.seen_cylinder(&from.model, face, basis).ok()?;
    let c = seen.cylinder;
    let way = match seen.on {
        [true, false] => seen.way,
        [false, true] => -seen.way,
        [false, false] => return None,
        // Both are drawn: the one on the side of the axis, as the sheet draws it, that `at_mm` is on.
        // However close the two lines are on paper, the axis lies between them.
        [true, true] => {
            let axis = on.frame.to_paper(c.origin);
            let (out, at) = (on.frame.to_paper(c.origin + seen.way * c.radius) - axis, at_mm - (on.centre + axis));
            if solidcraft_kernel::direction_cosine([out.x, out.y, 0.0], [at.x, at.y, 0.0])? > 0.0 { seen.way } else { -seen.way }
        }
    };
    Some(Outline { seen, way })
}

/// How a command's answer says where a reference stands with the model: the status's word, why
/// it failed, is lost or can't be measured, and the candidates when several things match or the
/// leads when it is lost. Balloons say it the same way.
pub(super) fn status_words(status: Status) -> (&'static str, Option<String>, Vec<CandidateResult>) {
    match status {
        Status::Ok => ("ok", None, Vec::new()),
        Status::Overridden => ("overridden", None, Vec::new()),
        Status::Ambiguous(found) => ("ambiguous", None, found.into_iter().map(candidate).collect()),
        Status::Suppressed => ("suppressed", None, Vec::new()),
        Status::Failed(why) => ("failed", Some(why), Vec::new()),
        Status::Lost(why, leads) => ("lost", Some(why), leads.into_iter().map(candidate).collect()),
        Status::Unmeasurable(why) => ("unmeasurable", Some(why), Vec::new()),
    }
}

fn candidate(c: Candidate) -> CandidateResult {
    match c {
        Candidate::Edge { body, index } => CandidateResult::Edge { body, index },
        Candidate::Corner(p) => CandidateResult::Corner([p.x, p.y, p.z]),
        Candidate::Face { body, index } => CandidateResult::Face { body, index },
    }
}

#[cfg(test)]
#[path = "drawing_dimension_tests.rs"]
mod tests;
