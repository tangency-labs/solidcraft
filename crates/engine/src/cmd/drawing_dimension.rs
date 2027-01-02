//! `drawing.dimension.add`, `.edit`, `.repair`, `.attach`, `.inspect` and `.snaps` (W19d, #4896; B5,
//! #4892; #32542; #29986): a dimension on a saved view of the open drawing, its settings, a new name
//! for a reference it lost, a reference moved onto something else, what it reads now, and where its
//! text snaps while it is dragged; and `drawing.dimension_spacing.set`, how far the drawing places a
//! new one from what it measures. What a dimension measures is picked (a point, or an edge's index)
//! and saved by name, never by the point picked ([`solidcraft_doc::Document::edge_reference`]); its
//! value comes from the model each time it is read ([`solidcraft_doc::Document::resolve_dimensions`]).
//! Adding, editing, repairing and attaching are one undo step of the drawing each, and none of the
//! commands evaluates the model.

use std::collections::BTreeMap;
use std::sync::Arc;

use cad_geom::dimension_snap::{Distances, Drawn, Snap, SnapKind, Snaps};

use cad_values::{Seg2, Vec2, Vec3};
use serde_json::{Value, json};
use solidcraft_doc::display_units::unit_scale;
use solidcraft_doc::drawing::centre_line::ENDS;
use solidcraft_doc::drawing::centre_mark::CentreMark;
use solidcraft_doc::drawing::dimension::{
    AngleArm, AngleLine, Annotated, Candidate, CentreEnd, CornerPick, DEFAULT_DECIMALS, Dimension, DimensionKind, DimensionRole, DimensionSpacing,
    DimensionTolerance, EdgePick, Extreme, LinePick, ModelDimension, ModelEdge, ModelFace, ModelPoint, Reference, Resolved, RoundFace, SecondUnit,
    SeenCylinder, SetKind, Silhouette, Status, TextPlace, along_view, check_centre_angle, check_centres, check_chain_length, check_set_targets,
};
use solidcraft_doc::drawing::flat_ref::{FlatFeatures, FlatKind, FlatRef};
use solidcraft_doc::drawing::length_format::LengthFormat;
use solidcraft_doc::drawing::line_maths::LineCoords;
use solidcraft_doc::drawing::measure::{self, LinearDirection, Reading, SilhouetteSide};
use solidcraft_doc::drawing::{ByNumber, Drawing, kept_by_number};
use solidcraft_doc::ids;
use solidcraft_feature_drawing::view_break;
use solidcraft_geom::Aabb2;
use solidcraft_geom::prelude::*;

use solidcraft_geom::paper::Scene;
use solidcraft_geom::paper::annotate::EndStyle;
use solidcraft_sketch::{PaperFonts, TextStyle};

use super::CommandSpec;
use super::drawing_model_dimensions::{one_wall, shown_as};
use super::drawing_view::{check_drawn, drawn_warning};
use crate::drawing_dimension_paper::{
    Drag, GAP_MM, LineRole, NotDragged, OnPaper, SET_STEP_MM, Text, TextDirection, Turn, dragged_with, half_of, laid_out, paper_group,
    set_dimension_text,
};
use crate::drawing_scene::{NO_PLACE, ShapeNow, moved};
use crate::drawing_view::{NamedBodies, Room};
use crate::params::bad;
use crate::schema::drawing_dimension::{
    AddParams, AngleLineParam, ArmParam, ArrowResult, AttachParams, AttachPickParam, BendParam, CandidateResult, CentreEndParam, CentrePickParam,
    CornerParam, DimensionLayoutResult, DimensionResult, DimensionSet, EdgeParam, EditParams, EditResult, FaceParam, FlatPlaceParam, FollowedResult,
    InspectParams, KindParam, MemberResult, OverallAxis, PickParam, RepairParams, SetPointParam, SilhouetteParam, SlotParam, SnapResult, SnapsParams,
    SnapsResult, SpacingParams, SpacingResult, ToleranceParam,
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
const ATTACH: &str = "drawing.dimension.attach";
const ATTACH_CONTRACT: TypedContract<AttachParams> = TypedContract::new();
const SPACING: &str = "drawing.dimension_spacing.set";
const SPACING_CONTRACT: TypedContract<SpacingParams> = TypedContract::new();
const SNAPS: &str = "drawing.dimension.snaps";
const SNAPS_CONTRACT: TypedContract<SnapsParams> = TypedContract::new();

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
            "view: a saved view's id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); kind: {linear: {a, b: corners, direction?: aligned (default), horizontal, vertical or {along: [x, y]}, \
             reading?: projected (default) or true}}, {length: {edge, direction?, reading?}}, {angle: {a, b: lines, each an edge \
             (straight, or round and seen edge-on; also as {edge: an edge}) or {axis: a cylinder or cone face} for its axis; reading?, other_side?}}, \
             {radial: {edge: a circle or an arc the view sees face on, diameter?: by default for a whole circle or \
             half a turn or more, linear?: a diameter shown as a linear dimension, horizontal, vertical or {along: [x, y]}}}, {pitch: {circle: a pitch circle's id on the same view, diameter?: true (default, its PCD) or false: \
             it follows the holes, is lost while the circle is deleted, and its text starts as the drawing's pitch_text}}, \
             {centres: {a, b: each {mark: a centre mark's id}, {line_end: {line: a centre line's id, end: a or b}}, {line: a centre \
             line's id}, {circle: a pitch circle's id} (its centre), {point: a corner} or {edge: a straight edge}, the centre ones on \
             the same view; direction?, reading?: as a linear one's: between points as a linear one, square to a line (aligned and \
             projected only), between two parallel lines; it follows the model through them and is lost while one is deleted}}, \
             {centre_angle: {a, b: each {line: a centre line's id}, {edge: a straight edge} or {radius: {circle: a pitch circle's id, \
             hole: its hole's number from 0}}, reading?, other_side?: as an angle's: between lines as an angle, between two radii of \
             one pitch circle the angle at its centre from one hole to the other (no other_side)}}, {cylinder: {face: a face of a whole cylinder the view doesn't see end-on, read as ⌀ between its \
             silhouettes}}, {sphere: {face: a face of a sphere, read as S⌀ when the body's faces on it are the whole sphere, else as SR \
             on the arc of its outline in the view that is on them}}, {cone: {face: a face of a cone whose two silhouettes in the view \
             are on it, read as its included angle, foreshortened unless the view's plane holds its axis}}, {torus: {face: a face of a torus, \
             the round of a round part's edge, on a view square to its axis: read as R, the tube's radius, on the arc of its outline that is on it}}, {silhouettes: {a, b: {face, side: near or far, the silhouette nearer the other cylinder or farther}, \
             direction?: as a linear one's, aligned being square to them}: two of one cylinder make its cylinder dimension}, \
             {faces: {a, b: flat, parallel faces the view sees edge-on, or an outside cylinder or sphere, read at its tangent square to the direction, \
             direction?: as a linear one's, aligned being square to a flat one (two curved faces take a direction)}}, \
             {overall: {body: a body's name, path?, direction?: horizontal (its width, default) or vertical (its height): its size in the view with rounded corners included, \
             between the two flat faces that bound it, or to the tangent of a cylinder or sphere where it bounds the body, saved as a faces dimension. \
             A body bounded on both sides by one whole cylinder or circle takes its diameter (a cylinder or radial diameter dimension). \
             Where a corner, or the outermost point of a curved edge, is the body's extreme on each side instead, as a mitred or slanted end's is, it is measured between those points (a linear dimension).}} or \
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
             corner a point, {point} (measured horizontally, vertically or along a direction, a point where no corner is can be \
             a circle's, an arc's or another curved edge's outermost point that way or the other, saved as that edge), {edges: [2 to 16 edges, or one: its end that no other edge reaches, as a dome's tip on its axis]}, {centre: an edge that is a circle or an arc}, {midpoint: a straight edge, its middle}, {slot_centre: either round end of a slot, the middle between the two}, {extreme: a circle, an arc or another curved edge, side: low or high} (that edge's outermost point against or along the dimension's direction, whatever else is at that point; measured horizontally, vertically or along a direction, and not on a section view) or {intersection: {a, b}} (the virtual sharp where two lines meet, each {edge} or {axis: a cylinder or cone face}, with its own path?), and a face a point on \
             it, {point} or {body, index}, each with path?: the \
             occurrences its body is placed through, from the top; offset_mm?: the dimension line's distance on paper, signed, on the view's own axes: a linear, length, chain or set one's line is above or left of what it measures when positive, below or right when negative, and a turned view turns those sides with it (default the drawing's dimension spacing, 10 unless drawing.dimension_spacing.set changes it; new face dimensions (including overall dimensions measured between faces) clear the farther face end on that side; past its circle's rim for a diameter shown as a linear dimension; a linear, length, chain or set one's on the side away from what it measures; a single linear, radial or overall dimension, chain or baseline uses the other side if only that side fits in the drawing space; a chain or baseline can also move closer if both sides cross the border; an ordinate set uses the other side, or moves closer, where its own would lie over another view or off the paper); text?: centred (default) or {at: [x, y]} from the view's centre; text_to_mm?: [x, y], where its text's centre goes, or line_through_mm?: [x, y], a point its line, arc or leader passes through, in paper mm from the sheet's lower-left corner, as edit's drag (instead of offset_mm and text; not a set's yet); decimals?: 0..6 (default 2; a length that would read 0 there shows its first digit); text_height?: the height its text is set at, in millimetres, 1 to 50 (default: the drawing's); length_format?: decimal (with its own decimals) or fractional_inch, where the drawing's unit is the inch (default: the drawing's), with fraction_denominator?: 2, 4, 8, 16, 32 or 64; alternate_unit?: its second unit (#22084): drawing (the default: the drawing's), none, or {unit, decimals, place} as drawing.set takes it; override_text?: its text, in which {value} is its measured number as it reads alone (⌀12.00), so `2× {value} THRU` follows the model, and {{ and }} are a brace each (not a chain's or a set's); first_end?, second_end?: how its lines end at the first thing it measures from and at the other end, each over its sheet's, filled_arrow, closed_arrow, open_arrow, oblique, dot, open_circle or none (a chain's or a set's at every member; a radius has a first end only, a diameter's first is the rim nearest its text, and an ordinate set has neither); jogged?: true for a radius whose line is jogged and starts near the arc, not at its centre (where the radius is over 18.5 mm on paper; default false); tolerance?: {plus, minus}, {upper, lower} (in the drawing's units, degrees for an angle) or {fit: \"H7\"} shown in ISO 129-1 layout (not a chain's or a set's); role?: normal (default), auxiliary (a reference dimension, in parentheses) or exact (a basic dimension, boxed), never with a tolerance (not a chain's or a set's); dry_run?: true to answer what it would add, adding nothing (no id is taken, no undo step) → what drawing.dimension.inspect answers for it. Saved by the edges' names, never the points picked; one the \
             view can't measure, or on a part it doesn't draw, is refused. For cylinder, faces and silhouettes dimensions, a drag can refuse a line between the measured ends. If so, place it past an end. This is the way to dimension a view, never a free line or text note; drawing.dimension.from_model brings the model's own dimensions in. One undo step; no model is evaluated.",
        ),
    CommandSpec::new(EDIT, "Edit Drawing Dimension", crate::checked!("drawing.dimension.edit", edit)).begins_edit_when(crate::edit_start::changes_editor_fields)
        .icon("dimension")
        .in_drawing()
        .doc_only()
        .contract(&EDIT_CONTRACT)
        .output(output_schema_for::<EditResult>)
        .params(
            "dimension: its id; set: {offset_mm?: signed, as add's, on the view's own axes (positive above or left, and a turned view turns those sides with it; an ordinate set uses the other side, or moves closer, where its own would lie over another view or off the paper), text?: centred or {at: [x, y]}, decimals?: 0..6, text_height?: the height its text is set at, in millimetres, 1 to 50, or null to set it at the drawing's again, text_direction?: aligned (with and above its line) or unidirectional (horizontal), or null to sit as the drawing's standard sets it again, length_format?: decimal or fractional_inch, or null to write its length as the drawing does again, fraction_denominator?: 2, 4, 8, 16, 32 or 64 (alone, the fraction of a fractional one), alternate_unit?: drawing (the drawing's again), none, or {unit, decimals, place}, override_text?: its text ({value} is its measured number as it reads alone, {{ and }} a brace each; without {value} it is shown instead of the number), or null to show the number again; first_end?, second_end?: as add's, each filled_arrow, closed_arrow, open_arrow, oblique, dot, open_circle or none, or null for its sheet's; jogged?: a radius's, as add's; tolerance?: {plus, minus}, {upper, lower}, {fit: \"H7\"}, or null to remove it; role?: normal, auxiliary (in parentheses) or exact (boxed), an auxiliary or exact one without a tolerance (both refused while it shows those of the sketch dimension it was brought in from: sketch.dimension_tolerance changes them there); direction?, reading?: a linear or length dimension's, reading? and other_side?: an angle's, diameter?: a radial dimension's, linear?: a diameter's way as a linear dimension, or null for a leader again, direction?: a chain's, a set's or a silhouettes one's, targets?: a set's {remove?: [numbers from 0, each once], add?: [corners or centre annotations, as add's]}, taken out first, then added after the rest, the set kept as one dimension; a drag (not a set's yet), instead of offset_mm and text: text_to_mm?: [x, y], where its text's centre goes, or line_through_mm?: [x, y], a point its line, arc or leader (a baseline set's nearest line, the end of an ordinate set's leaders) passes through, each in paper mm from the sheet's lower-left corner, as inspect's layout} → {dimension, changed: [fields], warnings?: a sketch dimension's tolerance it no longer shows, as another direction or other_side measures another size}. For cylinder, faces and silhouettes dimensions, a drag can refuse a line between the measured ends. If so, place it past an end. What it measures stays, a set's targets aside: to measure something else, add a new one; a set its view can't measure after the change, or a target on a part the view doesn't draw, is refused. One undo step, none when nothing changes; no model is evaluated.",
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
             view, place and settings stay, and one the view can't measure is refused. Unless the pick is what the sketch dimension it was brought \
             in from measures, it no longer shows that one's tolerance (a warning says so). One undo step; no model is evaluated.",
        ),
    CommandSpec::new(ATTACH, "Attach Drawing Dimension", crate::checked!("drawing.dimension.attach", attach)).begins_edit_when(crate::edit_start::not_a_dry_run)
        .icon("dimension")
        .in_drawing()
        .doc_only()
        .contract(&ATTACH_CONTRACT)
        .output(output_schema_for::<DimensionResult>)
        .params(
            "dimension: its id; slot: which of its references, as repair names them, and a length's two ends `a` (its first end \
             as measured) and `b`; pick: what that reference goes onto, {edge}, {corner} or {face}, each as add takes it, path? \
             included; dry_run?: true to answer what it would make, changing nothing → what drawing.dimension.inspect answers for it. \
             A reference that reads moves as well as a lost or ambiguous one, and it is named as add names a pick. A corner for a \
             length's end makes it a linear dimension from its other end, measured the way the length was (an aligned, projected \
             length along the line its view showed); two silhouettes of one cylinder make its cylinder dimension, as add has it. Its \
             id, view, place and settings stay; one its view can't measure, or on a part it doesn't draw, is refused in add's words. \
             Saved by name. On something else, it no longer shows the tolerance of the sketch dimension it was brought in from (a warning says so). One undo step, none when nothing changes; no model is evaluated.",
        ),
    CommandSpec::new(SPACING, "Set Dimension Spacing", crate::checked!("drawing.dimension_spacing.set", spacing))
        .icon("edit")
        .in_drawing()
        .doc_only()
        .contract(&SPACING_CONTRACT)
        .output(output_schema_for::<SpacingResult>)
        .params(
            "offset_mm?: how far a new dimension's line sits from what it measures, on paper, when add is given no offset or \
             drag: more than 0, at most 5000 (default 10) → {spacing: {offset_mm}, own: whether the drawing keeps a spacing of its \
             own (false: the default, saved as nothing), changed: [fields]}. A dimension already placed keeps its offset. With no \
             offset it changes nothing and answers the spacing. One undo step if changed.",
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
             why?, value? (model mm, or degrees for an angle; a chain's overall, a set's farthest target), foreshortened?, first_end, second_end: how its lines end at each end, its own or its sheet's, text? (none for a chain or a set; its text with {value} filled in), measured_text?: its number as it reads with no text of its own, followed?: {tolerance?, role} of the sketch dimension record.tolerance_from names, as saved there, when it has any and this still reads its value: shown unless the record has its own, members?: a chain's [{value, text}] from its first point, or a set's for each target, last_good? (the value it last read, kept when the design is saved, when it has none now), exact, candidates?: [{edge: {body, index}}, {corner: [x, y, z]} or {face: {body, index}}]: \
             what an ambiguous name finds, or a lost one's leads; one of a slot's kind passes back to drawing.dimension.repair as it \
             stands, warnings?: its view edited since to leave out a part it measures, layout?: where it sits on its view's sheet \
             now, in paper mm from the sheet's lower-left corner, its lines before an arrowhead stops one: {extension_lines, \
             dimension_lines: [[[x, y], ..]], arrows: [{tip, points: the unit direction, end: first or second}], text_boxes: [[4 corners]]: start and end \
             on the line's side, then end and start on the far side} (none when it isn't drawn; one the sheet leaves out for its \
             limits, or on a view whose lines fail, still has one, and drawing.scene's drawn says; none while its text waits for a \
             font, which is never waited for here), layout_why?: why it has no layout, or no box for its text, when status \
             doesn't say}. Read-only; no model is evaluated.",
        ),
    CommandSpec::new(SNAPS, "Drawing Dimension Snaps", crate::checked!("drawing.dimension.snaps", snaps))
        .icon("dimension")
        .in_drawing()
        .read_only()
        .noundo()
        .doc_only()
        .contract(&SNAPS_CONTRACT)
        .output(output_schema_for::<SnapsResult>)
        .params(
            "dimension: its id → {dimension, unit?: its line's unit direction on the sheet, across: [{at_mm, kind, steps?, fraction?}], \
             along: [{at_mm, kind: centre}]}: where its text's centre snaps while it is dragged, in paper mm from the sheet's lower-left \
             corner, across its line (along unit turned a quarter left) and along it. Across: part_offset, the drawing's dimension spacing (10 mm \
             unless drawing.dimension_spacing.set changes it) past the outermost point it measures; spacing (steps 1 to 3), whole 7 mm spacings either side of each parallel dimension line beside it on the \
             sheet; fraction ([num, den]: 1/2, 1/3, 2/3, 1/4, 3/4) of the gap between two of them next to each other. Along: centre, the \
             middle between its extension lines. Only a linear, length, cylinder, silhouettes, faces, flat distance or flat length dimension's text is dragged along \
             a line: the others have none. Put its text there with drawing.dimension.edit's text_to_mm. Read-only; no model is evaluated.",
        ),
];

/// Whether body `name`, placed through `path`, counts when a corner is named on a view: every
/// body when the view could not be resolved, otherwise the bodies that view draws (#25952).
fn body_is_drawn(drawn: Option<&NamedBodies>, path: &[u64], name: &str) -> bool {
    drawn.is_none_or(|bodies| bodies.left_out(path, name).is_none())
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
    let (_, dimension) = new_dimension(s, request)?;
    let id = dimension.id;
    s.edit_drawing(ADD, |d| {
        d.add_dimensions([Arc::new(dimension)]);
        Ok(())
    })?;
    answer(s, ADD, id)
}

/// The dimension `request` asks for, placed on the open drawing of `s` but not added to it, and a copy of
/// that drawing as it is: what `drawing.dimension.add` adds and a preview shows ([`previewed`]).
fn new_dimension(s: &mut Session, request: AddParams) -> Result<(Drawing, Dimension)> {
    let mut record = Drawing::clone(s.drawing(ADD)?);
    let view = request.view.resolve(s, ADD)?;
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
    // A point picked where no corner is can end at a circle's or an arc's outermost point along the
    // dimension's own direction (#28247): the way the view shows that direction, in the model.
    let along = match &request.kind {
        KindParam::Linear { direction, .. }
        | KindParam::Chain { direction, .. }
        | KindParam::Baseline { direction, .. }
        | KindParam::Ordinate { direction, .. } => {
            let direction = (*direction).unwrap_or(LinearDirection::Aligned);
            record.resolve_view(view).ok().and_then(|resolved| along_view(&resolved.basis, direction))
        }
        _ => None,
    };
    let names = Names { s, drawn: drawn.as_ref().map(|view| NamedBodies::new(s, view)), cmd: ADD, along };
    let (doc, model) = (&s.doc, &s.model);
    let edge = |e: &EdgeParam| names.edge(e);
    let corner = |c: &CornerParam| names.corner(c);
    let face = |f: &FaceParam| names.face(f);
    // A chain's point or a set's: a centre annotation of the view, or a corner.
    let set_point = |p: &SetPointParam| match p {
        SetPointParam::Corner(c) => corner(c),
        SetPointParam::Centre(pick) => centre_point(&record, Some(view), pick, ADD),
    };
    let arm = |a: &ArmParam| match a {
        ArmParam::Edge(e) => edge(e).map(AngleArm::Edge),
        ArmParam::Line(line) => names.line(line),
    };
    let choose_diameter = matches!(request.kind, KindParam::Radial { diameter: None, linear: None, .. });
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
        KindParam::Radial { edge: e, diameter, linear } => {
            // A linear one is a diameter: asking for it says which.
            DimensionKind::Radial { edge: edge(&e)?, diameter: diameter.unwrap_or(linear.is_some()), linear }
        }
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
    let jogged = request.jogged.unwrap_or(false);
    if jogged && !kind.is_plain_radius() {
        return Err(bad(ADD, JOGGED_RULE));
    }
    let clear_face_ends = drag.is_none() && matches!(kind, DimensionKind::Faces { .. });
    let new = NewDimension {
        view,
        kind,
        // A drag puts the line at an offset of its own: no side or fit is worked out for it to replace.
        offset_mm: request.offset_mm.or_else(|| drag.is_some().then(|| record.dimension_spacing().offset_mm)),
        text: request.text,
        decimals: request.decimals,
        override_text,
        text_height: request.text_height,
        length_format,
        alternate_unit: request.alternate_unit.and_then(|choice| choice.0),
        tolerance,
        role,
        tolerance_from: None,
        first_end: request.first_end.map(|style| style.0),
        second_end: request.second_end.map(|style| style.0),
        jogged,
        choose_diameter,
        fit_sheet,
        clear_face_ends,
    };
    let (mut dimension, _) = placed(s, &mut record, ADD, new)?.map_err(Refused::error)?;
    // Placed where the pointer puts its text, by the drag that moves a placed one.
    if let Some(drag) = drag {
        let mut staged = record.clone();
        staged.add_dimensions([Arc::new(dimension.clone())]);
        (dimension.offset_mm, dimension.text) = Ready::of(s, &staged, dimension.id, ADD)?.at(drag, None)?;
    }
    Ok((record, dimension))
}

/// Why another dimension than a radius can't be jogged.
const JOGGED_RULE: &str = "`jogged` is a radius's: a circle's, an arc's, a pitch circle's or a cut-out's, not a diameter's";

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

/// How `drawing.dimension.add` names what its picks pick, each on its own occurrence path: a corner
/// among the bodies the view draws when `drawn` has the view (#25952), else among every body. One
/// rule for add and attach.
struct Names<'a> {
    s: &'a Session,
    drawn: Option<NamedBodies<'a>>,
    cmd: &'static str,
    /// The unit direction the dimension measures along, in the design's frame, for a point picked
    /// where no corner is to be a circle's or an arc's outermost point that way (#28247); `None`
    /// for an aligned dimension and for what is not a dimension's point.
    along: Option<Vec3>,
}

impl Names<'_> {
    fn edge(&self, e: &EdgeParam) -> Result<ModelEdge> {
        self.s.doc.edge_reference(&self.s.model, &e.pick, &e.path).map_err(|why| bad(self.cmd, why.to_string()))
    }

    fn corner(&self, c: &CornerParam) -> Result<ModelPoint> {
        let drawn = |name: &str| body_is_drawn(self.drawn.as_ref(), &c.path, name);
        let view = self.drawn.as_ref().map(|d| &d.view.view);
        self.s.doc.corner_reference_along(&self.s.model, &c.pick, &c.path, view, drawn, self.along).map_err(|why| bad(self.cmd, why.to_string()))
    }

    fn face(&self, f: &FaceParam) -> Result<ModelFace> {
        self.s.doc.face_reference(&self.s.model, &f.pick, &f.path).map_err(|why| bad(self.cmd, why.to_string()))
    }

    /// An angle's line: an edge, or the axis of a cylinder or cone face.
    fn line(&self, line: &LinePick) -> Result<AngleArm> {
        self.s.doc.line_reference(&self.s.model, line).map(AngleArm::from).map_err(|why| bad(self.cmd, why.to_string()))
    }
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
/// faces, flat or round, the diameter of the one round that bounds it, or its two extreme points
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
    /// Its own second unit; the drawing's when none.
    pub alternate_unit: Option<SecondUnit>,
    pub tolerance: Option<DimensionTolerance>,
    /// Auxiliary or exact; normal when none.
    pub role: Option<DimensionRole>,
    /// The sketch dimension whose tolerance and role it shows, when it has neither of its own.
    pub tolerance_from: Option<ModelDimension>,
    /// How its lines end at each end over its sheet's, when given.
    pub first_end: Option<EndStyle>,
    pub second_end: Option<EndStyle>,
    /// A radius whose line is jogged and starts near the arc.
    pub jogged: bool,
    /// A radial dimension whose diameter is left to the default.
    pub choose_diameter: bool,
    /// A radial, overall, chain or baseline dimension placed without a drag.
    pub fit_sheet: bool,
    /// A faces dimension given clearance from its farther end.
    pub clear_face_ends: bool,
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
        // The drawing's spacing, until a linear, length, chain or set one takes its side below.
        offset_mm: new.offset_mm.unwrap_or(record.dimension_spacing().offset_mm),
        text: new.text.unwrap_or(TextPlace::Centred),
        decimals: new.decimals.unwrap_or(DEFAULT_DECIMALS),
        override_text: new.override_text,
        tolerance: new.tolerance,
        role: new.role.unwrap_or_default(),
        last_good: None,
        from_model: None,
        tolerance_from: new.tolerance_from,
        text_height: new.text_height,
        // Set by an edit; a new one follows its drawing.
        text_direction: None,
        length_format: new.length_format,
        alternate_unit: new.alternate_unit,
        first_end: new.first_end,
        second_end: new.second_end,
        extension_from_point: false,
        extension_beside_round: false,
        jogged: new.jogged,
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
        && !new.jogged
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
        dimension.offset_mm = record.dimension_spacing().offset_mm * side_by_default(from, record, new.view, *direction, &r.points);
    }
    if new.offset_mm.is_none()
        && linear_of(&dimension.kind).is_some()
        && let Some(radius) = read.first().and_then(|r| paper_radius(record, new.view, &r.points))
    {
        dimension.offset_mm += radius;
    }
    if new.offset_mm.is_none()
        && let DimensionKind::FlatDistance { direction, .. } | DimensionKind::FlatLength { direction, .. } = &dimension.kind
        && let Some(r) = read.first()
        && let Some(offset) = outside_the_flat(from, record, new.view, *direction, &r.points)
    {
        dimension.offset_mm = offset;
    }
    if (fit_sheet || new.clear_face_ends)
        && let Some(r) = read.first()
        && let Some(offset) = placement_offset(s, record, &dimension, r, cmd, fit_sheet, new.clear_face_ends)
    {
        dimension.offset_mm = offset;
    }
    Ok(Ok((dimension, read.into_iter().next())))
}

/// Encode a new offset before checking its paper layout. If only the other side fits,
/// encode the same clearance against that side's ends.
fn placement_offset(
    s: &Session,
    d: &Drawing,
    dimension: &Dimension,
    resolved: &Resolved,
    cmd: &str,
    fit_sheet: bool,
    clear_face_ends: bool,
) -> Option<f64> {
    let on = crate::drawing_view::view_on_sheet(s, d, dimension.view, dimension.kind.flat_body().is_none(), cmd).ok()?;
    let extra = if clear_face_ends {
        crate::drawing_dimension_paper::face_end_clearance(dimension, resolved, &on.frame, on.rotation, on.breaks.as_ref())
    } else {
        None
    };
    let stored = |offset: f64| match extra {
        Some([negative, _]) if offset < 0.0 => offset - negative,
        Some([_, positive]) => offset + positive,
        None => offset,
    };
    let offset = dimension.offset_mm;
    let default = stored(offset);
    if !fit_sheet {
        return Some(default);
    }
    let room = d.view(dimension.view).and_then(|view| crate::drawing_view::paper(d, view.sheet, cmd).ok()).and_then(|sheet| {
        // Single linear dimensions also need to clear the title block.
        if matches!(dimension.kind, DimensionKind::Linear { .. } | DimensionKind::Centres { .. }) {
            Room::on(&sheet, cmd).ok()
        } else {
            Some(Room { space: sheet.drawing_space().ok()?, block: None })
        }
    });
    let Some(room) = room else { return Some(default) };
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
    let mut candidate = dimension.clone();
    let mut fits_at = |offset| {
        candidate.offset_mm = stored(offset);
        fits(&candidate)
    };
    if fits_at(offset) != Some(false) {
        return Some(default);
    }
    match fits_at(-offset) {
        Some(true) => return Some(stored(-offset)),
        Some(false) => {}
        None => return Some(default),
    }
    if matches!(dimension.kind, DimensionKind::Chain { .. } | DimensionKind::Baseline { .. }) {
        let nearest = crate::drawing_dimension_paper::stack_mm_for(text_height_mm);
        for side in [offset.signum(), -offset.signum()] {
            let mut distance = offset.abs() - SET_STEP_MM;
            while distance >= nearest {
                let offset = side * distance;
                match fits_at(offset) {
                    Some(true) => return Some(stored(offset)),
                    Some(false) => {}
                    None => return Some(default),
                }
                distance -= SET_STEP_MM;
            }
        }
    }
    Some(default)
}

/// The dimension's lost or ambiguous reference put onto the pick ([`repair_reference`]), and what
/// inspect answers for it. It goes on following a sketch dimension's tolerance only where that one
/// measures what was picked ([`still_sketched`]), and says so when it stops, as an attach does.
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
    let mut left = None;
    repair_reference(s, REPAIR, now, |s, copy| {
        let view = copy.dimension(id).map(|d| d.view).ok_or_else(unknown)?;
        let drawn = crate::drawing_view::drawn_view(s, copy, view).ok();
        let record = copy.dimension_index(id).and_then(|at| copy.dimensions.get_mut(at)).map(Arc::make_mut).ok_or_else(unknown)?;
        slot(&mut record.kind, request.slot)?.take(s, REPAIR, &request.pick, drawn.as_ref())?;
        if drawn.as_ref().is_none_or(|drawn| !still_sketched(s, record, request.slot, drawn)) {
            left = record.tolerance_from.take();
        }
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
    let warnings = no_longer_followed(s, left);
    answer_with(s, REPAIR, id, warnings)
}

/// Whether the reference `at` of `dimension`, just repaired, is what the sketch dimension whose
/// tolerance it follows measures there: what Model Dimensions finds for that one now ([`shown_as`]),
/// on `view`. The value can't tell, as another hole of the size reads the same. A circle, or its
/// centre, is also found at the other rim of a cylinder the sketch made ([`one_wall`]); on a cone, a
/// loft between two circles say, only where that one measures it.
fn still_sketched(s: &Session, dimension: &Dimension, at: SlotParam, view: &crate::drawing_view::DrawnView) -> bool {
    let Some(ModelDimension::Sketch { sketch, constraint }) = &dimension.tolerance_from else { return false };
    let mut kind = dimension.kind.clone();
    let Ok(repaired) = slot(&mut kind, at) else { return false };
    let radial = matches!(dimension.kind, DimensionKind::Radial { .. });
    let circle = repaired.circle(radial);
    shown_as(s, *sketch, constraint, view).iter_mut().filter_map(|shown| slot(shown, at).ok()).any(|found| match (found.circle(radial), &circle) {
        (Some(a), Some(b)) => a == *b || one_wall(s, *sketch, &a, b),
        _ => found == repaired,
    })
}

/// One reference of a record on a copy of the open drawing, for a repair to put a new name into.
#[derive(PartialEq)]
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
#[derive(PartialEq)]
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
                    let bodies = drawn.map(|view| NamedBodies::new(s, view));
                    *point = doc
                        .corner_reference_on(model, p, &path, drawn.map(|d| &d.view), |name| body_is_drawn(bodies.as_ref(), &path, name))
                        .map_err(named)?;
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
            (reference, _) => return Err(reference.refused(cmd)),
        }
        Ok(())
    }

    /// The circle or arc it names: a `radial` dimension's edge, or the one its point is the centre of.
    fn circle(&self, radial: bool) -> Option<ModelEdge> {
        match self {
            Slot::Edge(edge) if radial => Some(ModelEdge::clone(edge)),
            Slot::Point(ModelPoint::Body(point)) if point.centre => {
                let name = point.edges.first()?.clone();
                Some(ModelEdge { body: point.body.clone(), origin_feature: point.origin_feature, name, path: point.path.clone() })
            }
            _ => None,
        }
    }

    /// Why a pick of another kind doesn't go into this reference: the kind it takes.
    fn refused(&self, cmd: &str) -> EngineError {
        match self {
            Slot::Edge(_) => bad(cmd, "this reference is an edge: give {edge: …}"),
            Slot::Point(_) => bad(cmd, "this reference is a corner: give {corner: …}"),
            Slot::Face(_) => bad(cmd, "this reference is a face: give {face: …}"),
            Slot::Arm(AngleArm::Edge(_)) => bad(cmd, "this reference is an edge: give {edge: …}"),
            Slot::Arm(AngleArm::Axis(_)) => bad(cmd, "this reference is an axis: give {face: …}, a face of the cylinder or cone"),
            Slot::Centre(_) => bad(cmd, CENTRE_REFERENCE),
        }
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
/// [`Slot::Centre`], a model one a model slot; a repair's ([`slot_as`]).
fn slot(kind: &mut DimensionKind, slot: SlotParam) -> Result<Slot<'_>> {
    slot_as(kind, slot, REPAIR)
}

/// The reference of `kind` that `slot` names, as [`slot`] says, refused in `cmd`'s name for a slot
/// `kind` hasn't got: one list for repair and attach.
fn slot_as<'a>(kind: &'a mut DimensionKind, slot: SlotParam, cmd: &str) -> Result<Slot<'a>> {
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
    found.ok_or_else(|| bad(cmd, format!("this dimension's slots are {fits}")))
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

/// `drawing.dimension_spacing.set`: the offset given replaces the drawing's own. A spacing back at
/// the default is kept as none, so the drawing saves as before ([`Drawing::set_dimension_spacing`]).
fn spacing(s: &mut Session, p: &Value) -> Result<Value> {
    let request: SpacingParams = crate::schema::read(SPACING, p)?;
    let before = s.drawing(SPACING)?.dimension_spacing();
    let after = DimensionSpacing { offset_mm: request.offset_mm.unwrap_or(before.offset_mm) };
    s.edit_drawing(SPACING, |d| {
        d.set_dimension_spacing(after);
        Ok(())
    })?;
    let changed = (before != after).then(|| "offset_mm".to_owned()).into_iter().collect();
    let own = s.drawing(SPACING)?.dimension_spacing.is_some();
    let spacing = serde_json::to_value(after).map_err(EngineError::from)?;
    serde_json::to_value(SpacingResult { spacing, own, changed, param_warnings: Vec::new() }).map_err(EngineError::from)
}

fn attach(s: &mut Session, p: &Value) -> Result<Value> {
    let request: AttachParams = crate::schema::read(ATTACH, p)?;
    if request.dry_run == Some(true) {
        // As add's dry run: the attach itself, on a copy of the session, so nothing it does stays.
        let mut reply = attached(&mut s.scratch(), &request)?;
        reply["dry_run"] = json!(true);
        return Ok(reply);
    }
    attached(s, &request)
}

/// The dimension `request` names, with the reference its slot names put onto its pick
/// ([`attached_kind`]), kept as one undo step, and what inspect answers for it. Its id, view, place
/// and settings stay, but on something else it no longer follows a sketch dimension's tolerance:
/// that one is the feature's it measured. Checked as add checks a new one: on parts its view draws, read before it is
/// kept (one its view can't measure would show nothing), and its anchors clear of its view's breaks.
fn attached(s: &mut Session, request: &AttachParams) -> Result<Value> {
    let id = request.dimension.0;
    let unknown = || no_dimension(ATTACH, id);
    let mut copy = Drawing::clone(s.drawing(ATTACH)?);
    let dimension = copy.dimension(id).ok_or_else(unknown)?.clone();
    let kind = {
        let drawn = crate::drawing_view::drawn_view(s, &copy, dimension.view).ok();
        let names = Names { s, drawn: drawn.as_ref().map(|view| NamedBodies::new(s, view)), cmd: ATTACH, along: None };
        attached_kind(s, &copy, &dimension, request.slot, &request.pick, &names)?
    };
    check_drawn(s, &copy, dimension.view, kind.references(), ATTACH)?;
    let record = copy.dimension_index(id).and_then(|at| copy.dimensions.get_mut(at)).map(Arc::make_mut).ok_or_else(unknown)?;
    let left = if record.kind == kind { None } else { record.tolerance_from.take() };
    record.kind = kind;
    let read = crate::drawing_view::ViewSessions::new(s)
        .read_on(&copy, &[(id, dimension.view)], solidcraft_doc::Document::resolve_dimensions)
        .map_err(|e| bad(ATTACH, e.to_string()))?;
    if let Some(resolved) = read.first() {
        if let Status::Unmeasurable(why) = &resolved.status {
            return Err(bad(ATTACH, why.clone()));
        }
        let now = copy.dimension(id).ok_or_else(unknown)?;
        super::drawing_break::check_dimension_anchors(&copy, now, resolved, ATTACH)?;
    }
    s.edit_drawing(ATTACH, |d| {
        *d = copy;
        Ok(())
    })?;
    let warnings = no_longer_followed(s, left);
    answer_with(s, ATTACH, id, warnings)
}

/// What a command that left `left`, the sketch dimension whose tolerance its dimension showed, says of
/// it: nothing when that one has no tolerance or role to miss.
fn no_longer_followed(s: &Session, left: Option<ModelDimension>) -> Vec<String> {
    left.filter(|from| s.doc.annotated(from).is_some_and(|theirs| !theirs.is_plain()))
        .map(|from| format!("it measures something else now, so it no longer shows the tolerance or role of {}", from.in_words(&s.doc)))
        .into_iter()
        .collect()
}

/// `dimension`'s kind with the reference `slot_param` names put onto `pick`, named as add names a
/// pick ([`Names`]), and made another kind of its family where add would make it: a corner for a
/// length's end makes a linear dimension ([`length_to_linear`]), and two silhouettes of one cylinder
/// its cylinder dimension. A reference that still finds what it names moves too, unlike a repair's.
fn attached_kind(
    s: &Session,
    d: &Drawing,
    dimension: &Dimension,
    slot_param: SlotParam,
    pick: &AttachPickParam,
    names: &Names,
) -> Result<DimensionKind> {
    if matches!(dimension.kind, DimensionKind::Length { .. }) && matches!(slot_param, SlotParam::A | SlotParam::B) {
        let AttachPickParam::Corner(corner) = pick else { return Err(bad(ATTACH, "a length's ends `a` and `b` take {corner: …}")) };
        return length_to_linear(s, d, dimension, slot_param == SlotParam::A, corner, names);
    }
    let mut kind = dimension.kind.clone();
    match (slot_as(&mut kind, slot_param, ATTACH)?, pick) {
        (Slot::Edge(edge), AttachPickParam::Edge(p)) => *edge = names.edge(p)?,
        (Slot::Point(point), AttachPickParam::Corner(p)) => *point = names.corner(p)?,
        (Slot::Face(face), AttachPickParam::Face(p)) => *face = names.face(p)?,
        // An angle's line keeps its kind, as a repair does: an edge for an edge, a face's axis for an axis.
        (Slot::Arm(arm), AttachPickParam::Edge(p)) if matches!(arm, AngleArm::Edge(_)) => *arm = AngleArm::Edge(names.edge(p)?),
        (Slot::Arm(arm), AttachPickParam::Face(p)) if matches!(arm, AngleArm::Axis(_)) => {
            *arm = names.line(&LinePick::Axis { pick: p.pick.clone(), path: p.path.clone() })?
        }
        (reference, _) => return Err(reference.refused(ATTACH)),
    }
    if let DimensionKind::Silhouettes { a, b, direction } = &kind {
        kind = s.doc.silhouettes_kind(&s.model, a.clone(), b.clone(), Some(*direction)).map_err(|why| bad(ATTACH, why.to_string()))?;
    }
    Ok(kind)
}

/// A length given `corner` for one end (`first`: its first end as measured, else its second): a
/// linear dimension from its other end, named as the corner it is there, to `corner` (#32542, Q3).
/// It measures the way the length did, so the new end changes how far it reads, not which way: an
/// aligned, projected length along the line its view showed; any other direction and reading as they
/// were. Refused when the length's edge isn't found, or the end it keeps isn't a corner (as a round
/// edge's line seen edge-on ends).
fn length_to_linear(s: &Session, d: &Drawing, dimension: &Dimension, first: bool, corner: &CornerParam, names: &Names) -> Result<DimensionKind> {
    let DimensionKind::Length { edge, direction, reading } = &dimension.kind else {
        return Err(bad(ATTACH, "only a length's ends are `a` and `b` here"));
    };
    // Read on this design, where the picks are named, not where its view draws the parts.
    let read = s.doc.resolve_dimensions(&s.model, d, &[dimension.id]).map_err(|e| bad(ATTACH, e.to_string()))?;
    let ends = read.first().and_then(|r| Some([*r.points.first()?, *r.points.get(1)?]));
    let [start, end] = ends.ok_or_else(|| bad(ATTACH, "this length's edge isn't found: repair it, then move its ends"))?;
    let kept = names.corner(&CornerParam { pick: CornerPick::Point(if first { end } else { start }), path: edge.path.clone() })?;
    let moved = names.corner(corner)?;
    let direction = match (direction, reading) {
        (LinearDirection::Aligned, Reading::Projected) => {
            let basis = d.resolve_view(dimension.view).map_err(|why| bad(ATTACH, why.to_string()))?.basis;
            LinearDirection::Along(basis.dir_to_local(end - start))
        }
        (other, _) => *other,
    };
    let (a, b) = if first { (moved, kept) } else { (kept, moved) };
    Ok(DimensionKind::Linear { a, b, direction, reading: *reading })
}

/// The tolerance and role of the sketch dimension that dimension `id` of the open drawing follows,
/// when that one has any and this still reads it: shown unless it has its own.
pub fn followed_tolerance(s: &Session, id: u64) -> Option<Annotated> {
    let d = s.drawing(INSPECT).ok()?;
    let dimension = d.dimension(id).filter(|dimension| dimension.tolerance_from.is_some())?;
    let read = crate::drawing_view::ViewSessions::new(s).read_on(d, &[(id, dimension.view)], solidcraft_doc::Document::resolve_dimensions).ok()?;
    read.into_iter().next()?.followed
}

/// Refuses an edit of dimension `id` that sets a tolerance or role over those of the sketch dimension
/// it follows, or takes those off: there is one, the sketch's, and it is changed there (RFC 0025, §7).
/// One of its own, from before the sketch dimension had any, can always be taken off.
fn keep_followed(s: &Session, id: u64, tolerance: Option<&Option<DimensionTolerance>>, role: Option<DimensionRole>) -> Result<()> {
    if tolerance.is_none() && role.is_none() {
        return Ok(());
    }
    let dimension = s.drawing(EDIT)?.dimension(id).ok_or_else(|| no_dimension(EDIT, id))?;
    let Some((from, theirs)) = dimension.tolerance_from.as_ref().zip(followed_tolerance(s, id)) else { return Ok(()) };
    let own = dimension.own();
    let asked = Annotated { tolerance: tolerance.cloned().unwrap_or_else(|| own.tolerance.clone()), role: role.unwrap_or(own.role) };
    let sets = !asked.is_plain() && asked != own;
    let takes_off = own.is_plain()
        && ((tolerance == Some(&None) && theirs.tolerance.is_some()) || (role == Some(DimensionRole::Normal) && !theirs.role.is_normal()));
    if !sets && !takes_off {
        return Ok(());
    }
    let from = from.in_words(&s.doc);
    Err(bad(EDIT, format!("it shows the tolerance and role of {from}: close the drawing and change them there, with sketch.dimension_tolerance")))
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
    // Another direction or side is another size, which a sketch dimension's tolerance isn't for.
    let now = s.drawing(EDIT)?.dimension(id).ok_or_else(|| no_dimension(EDIT, id))?;
    let left = now.tolerance_from.clone().filter(|_| turns(&now.kind, set));
    if left.is_none() {
        keep_followed(s, id, tolerance.as_ref(), set.role.map(RoleParam::role))?;
    }
    let targets = match &set.targets {
        None => None,
        Some(targets) => {
            // A set's targets change what it measures. Their numbers and their count are checked
            // first, so a refused edit looks nothing up; then the added ones are named as add names
            // them.
            let (view, kept, direction) = {
                let record = s.drawing(EDIT)?;
                let dimension = record.dimension(id).ok_or_else(|| no_dimension(EDIT, id))?;
                let kind = &dimension.kind;
                let direction = set.direction.or_else(|| kind.direction()).unwrap_or(LinearDirection::Aligned);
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
                (dimension.view, kept, direction)
            };
            // Named as add names them, among the bodies this view draws (#25952). The drawing
            // borrow ended above, so the view can be resolved before the picks borrow `s`.
            let resolved = {
                let record = s.drawing(EDIT)?;
                record.resolve_view(view).ok()
            };
            // A target where no corner is can be a circle's or an arc's outermost point along the
            // set's direction (#28247), as add names it.
            let along = resolved.as_ref().and_then(|resolved| along_view(&resolved.basis, direction));
            let drawn = resolved.map(|resolved| crate::drawing_view::DrawnView::new(s, resolved));
            let bodies = drawn.as_ref().map(|view| NamedBodies::new(s, view));
            let name = |p: &SetPointParam| match p {
                SetPointParam::Corner(c) => s
                    .doc
                    .corner_reference_along(
                        &s.model,
                        &c.pick,
                        &c.path,
                        drawn.as_ref().map(|d| &d.view),
                        |body| body_is_drawn(bodies.as_ref(), &c.path, body),
                        along,
                    )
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
    // A diameter turned from a leader into a linear dimension, or back, with no place given.
    let reshown = drag.is_none()
        && set.offset_mm.is_none()
        && set.linear.is_some_and(|way| drawing.dimension(id).is_some_and(|d| linear_of(&d.kind).is_some() != way.is_some()));
    if targets.is_some() || drag.is_some() || broken || reshown {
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
            placed = Some(Ready::of(s, &staged, id, EDIT)?.at(drag, None)?);
        }
        if reshown {
            placed = reshown_place(s, &staged, id);
        }
    }
    let changed = s.edit_drawing(EDIT, |d| change(d, id, set, targets, placed, tolerance))?;
    let reply = EditResult { dimension: ids::encode(id), changed, warnings: no_longer_followed(s, left), param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// Where dimension `id` of `d`, a diameter just turned from a leader into a linear dimension or back,
/// goes: a leader's offset is past its circle's rim, a linear one's is from the circle's middle, so
/// the same number would put a large circle's line inside it. Text placed on the sheet stays there.
/// None where its circle can't be read, which leaves its offset alone.
fn reshown_place(s: &Session, d: &Drawing, id: u64) -> Option<(f64, TextPlace)> {
    let dimension = d.dimension(id)?;
    // Its text is kept on the view's own axes, before the view's turn on its sheet.
    if let TextPlace::At([x, y]) = dimension.text
        && let Ok(centre) = d.view_centre(dimension.view)
        && let Ok(view) = d.resolve_view(dimension.view)
        && let Ok(kept) = Ready::of(s, d, id, EDIT).and_then(|ready| ready.at(Drag::Text(centre + Turn::of(view.rotation).on(Vec2::new(x, y))), None))
    {
        return Some(kept);
    }
    let read = crate::drawing_view::ViewSessions::new(s).read_on(d, &[(id, dimension.view)], solidcraft_doc::Document::resolve_dimensions).ok()?;
    let radius = paper_radius(d, dimension.view, &read.first()?.points)?;
    let offset = if linear_of(&dimension.kind).is_some() { dimension.offset_mm + radius } else { dimension.offset_mm.abs() - radius };
    Some((offset, dimension.text))
}

/// The radius on paper of the circle a radial dimension on `view` reads: its centre, then its rim.
fn paper_radius(d: &Drawing, view: u64, points: &[Vec3]) -> Option<f64> {
    let [centre, rim, ..] = points else { return None };
    Some(centre.dist(*rim) * d.resolve_view(view).ok()?.scale.value.factor())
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

/// Dimension `id` of a drawing made ready for a drag ([`Ready::at`]): read on the session its view
/// draws from and placed through its view's frame, as inspect's layout and the sheet read and place
/// it. What `drawing.dimension.add` and `.edit` drag by, and a [`DimensionDrag`] lays out from.
struct Ready {
    /// The command it is refused as.
    cmd: &'static str,
    dimension: Dimension,
    read: Resolved,
    on: crate::drawing_view::ViewOnSheet,
    /// Its view's lines, as its layout reads them ([`crate::drawing_dimension_paper::reads_view_lines`]):
    /// what an ordinate set's leaders stand off and the visible edges extension lines start past.
    shape: Option<ShapeNow>,
    /// Asks for a font to fall back to and doesn't wait: add and its dry run run on the window thread.
    lettering: PaperFonts,
    text_height_mm: f64,
    direction: TextDirection,
    /// What its lines end in, as the sheet draws them ([`Drawing::dimension_ends`]).
    ends: [EndStyle; 2],
}

impl Ready {
    /// Dimension `id` of `d` read and placed, refused as `cmd` in the sheet's words when it isn't read
    /// or its view isn't drawn.
    fn of(s: &Session, d: &Drawing, id: u64, cmd: &'static str) -> Result<Ready> {
        #[cfg(test)]
        drag_reads::count();
        let dimension = d.dimension(id).ok_or_else(|| no_dimension(cmd, id))?;
        let read = crate::drawing_view::ViewSessions::new(s)
            .read_on(d, &[(id, dimension.view)], solidcraft_doc::Document::resolve_dimensions)
            .map_err(|e| bad(cmd, e.to_string()))?;
        let read = read.into_iter().next().ok_or_else(|| bad(cmd, format!("dimension {} wasn't read", ids::encode(id))))?;
        let on = crate::drawing_view::view_on_sheet(s, d, dimension.view, dimension.kind.flat_body().is_none(), cmd).map_err(|why| bad(cmd, why))?;
        Ok(Ready {
            cmd,
            dimension: dimension.clone(),
            read,
            on,
            // Its view's lines, read for the kinds the sheet lays out from them, as `alone_on_sheet` reads them.
            shape: if crate::drawing_dimension_paper::reads_view_lines(&dimension.kind) {
                crate::drawing_scene::view_shape_now(s, d, dimension.view)
            } else {
                None
            },
            lettering: PaperFonts::new(&d.font, &d.language, false),
            text_height_mm: crate::drawing_dimension_paper::text_height_mm(d, dimension),
            direction: TextDirection::of(d),
            ends: d.dimension_ends(dimension),
        })
    }

    /// The offset and text place that put it where `drag`, a point of its sheet, puts it
    /// ([`crate::drawing_dimension_paper::dragged`]), its text's size from `text` when kept, or else
    /// set when the drag needs it. Refused in the drag's words when it can't place it there.
    fn at(&self, drag: Drag, text: Option<&Text>) -> Result<(f64, TextPlace)> {
        let half = || match text {
            Some(text) => half_of(text),
            None => half_of(&set_dimension_text(&self.read, &self.lettering, self.text_height_mm)),
        };
        let on = &self.on;
        let shape = ShapeNow::shape(self.shape.as_ref());
        dragged_with(&self.dimension, &self.read, &on.frame, on.rotation, on.breaks.as_ref(), self.direction, shape, drag.seen_from(on.centre), &half)
            .map_err(|why| {
                let words = match why {
                    NotDragged::NoPlace => NO_PLACE,
                    NotDragged::MemberTexts => "a chain's or a set's texts sit on their members: drag its line",
                    NotDragged::BetweenEnds => "the dimension line cannot be placed between the measured ends. Place it past an end.",
                    NotDragged::WithinSet => "a set's lines stand outside what it measures: drag past its outermost point on one side",
                    NotDragged::TextWaits => TEXT_WAITS,
                };
                bad(self.cmd, words)
            })
    }
}

/// Counts the dimensions [`Ready::of`] reads on this thread, for tests of what a drag reads again.
#[cfg(test)]
pub(crate) mod drag_reads {
    use std::cell::Cell;

    thread_local! {
        static READ: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn count() {
        READ.with(|read| read.set(read.get() + 1));
    }

    /// The reads since the last ask.
    pub(crate) fn take() -> usize {
        READ.with(|read| read.replace(0))
    }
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

/// A new flat pattern dimension's offset on view `view`: its line the drawing's dimension spacing
/// ([`Drawing::dimension_spacing`]) past the flat's outline on the side the measured places are
/// nearer, so it never lies across the flat. None where the view or its flat can't be read.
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
    let offset = drawing.dimension_spacing().offset_mm;
    Some(if high <= -low { high * factor + offset } else { low * factor - offset })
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
    if let Some(choice) = &set.alternate_unit {
        dimension.alternate_unit = choice.0.clone();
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
    if let Some(direction) = set.text_direction {
        dimension.text_direction = direction;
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
    let radial = matches!(dimension.kind, DimensionKind::Radial { .. } | DimensionKind::Pitch { .. } | DimensionKind::FlatRadial { .. });
    if set.diameter.is_some() && !radial {
        return Err(bad(EDIT, "`diameter` is a radial dimension's"));
    }
    if set.linear.is_some() && !matches!(dimension.kind, DimensionKind::Radial { .. }) {
        return Err(bad(EDIT, "`linear` is a radial diameter's"));
    }
    // An outermost point is found along the direction the dimension measures (#28247): another
    // direction would measure to another point, so it is a new dimension.
    let to_outermost = dimension.kind.ends_at_an_outermost_point()
        || targets.iter().flatten().flat_map(ModelPoint::references).any(|r| matches!(r, Reference::Point(p) if p.extreme.is_some()));
    if to_outermost && set.direction.is_some_and(|new| Some(new) != dimension.kind.direction()) {
        return Err(bad(
            EDIT,
            "a dimension to the outermost point of a circle or an arc measures along the direction it was added with: add a new dimension for another",
        ));
    }
    // The tolerance it showed is of the size the sketch dimension measures, even where another reads
    // the same: 80 across a square plate is 80 up it too.
    if turns(&dimension.kind, set) {
        dimension.tolerance_from = None;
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
        DimensionKind::Radial { diameter, linear, .. } => {
            if set.direction.is_some() || set.reading.is_some() || set.other_side.is_some() {
                let only = "a radial dimension has only `diameter` and `linear`: it reads its circle as the view sees it face on";
                return Err(bad(EDIT, only));
            }
            *diameter = set.diameter.unwrap_or(*diameter);
            *linear = set.linear.unwrap_or(*linear);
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
    // A radius made a diameter is no longer jogged, unless both are asked for.
    dimension.jogged = set.jogged.unwrap_or(dimension.jogged && dimension.kind.is_plain_radius());
    if dimension.jogged && !dimension.kind.is_plain_radius() {
        return Err(bad(EDIT, JOGGED_RULE));
    }
    Ok(changed_fields(&before, dimension))
}

/// Whether `set` makes a dimension of `kind` measure another way: along another direction, or on an
/// angle's other side.
fn turns(kind: &DimensionKind, set: &DimensionSet) -> bool {
    let (direction, _, other_side, _) = kind_settings(kind);
    set.direction.is_some_and(|new| Some(new) != direction) || set.other_side.is_some_and(|new| new != other_side)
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

/// One dimension of a drawing made ready to drag on its sheet: read once on the session its view draws
/// from, its view placed once, its texts set once and laid out once where it is. [`DimensionDrag::place`]
/// and [`DimensionDrag::scene`] are then arithmetic and one layout, so the window follows the pointer
/// with them; and `drawing.object.move` places with the same `place`, so what the drag shows is what
/// the release does.
pub struct DimensionDrag {
    ready: Ready,
    /// Its own text, as its layout sets it ([`set_dimension_text`]).
    text: Text,
    /// A chain's or a set's members' texts and an ordinate set's origin's, each by what it reads.
    members: Vec<(String, Text)>,
    /// Where a drag holds it on the sheet now ([`DimensionDrag::grip`]), or why it has nothing to hold,
    /// in inspect's words.
    grip: std::result::Result<Drag, String>,
}

impl DimensionDrag {
    /// Dimension `id` of the drawing open made ready to drag, refused as `drawing.object.move` refuses
    /// to move it.
    pub fn new(s: &Session, id: u64) -> Result<DimensionDrag> {
        DimensionDrag::of(s, s.drawing(super::drawing_object::MOVE)?, id, super::drawing_object::MOVE)
    }

    /// Dimension `id` of `d` (the drawing open, or a staged copy of it) made ready to drag, refused as `cmd`.
    pub(super) fn of(s: &Session, d: &Drawing, id: u64, cmd: &'static str) -> Result<DimensionDrag> {
        let ready = Ready::of(s, d, id, cmd)?;
        let (cap_mm, lettering) = (ready.text_height_mm, &ready.lettering);
        let text = set_dimension_text(&ready.read, lettering, cap_mm);
        let mut reads: Vec<String> = ready.read.members.iter().map(|member| member.text.clone()).collect();
        if matches!(ready.dimension.kind, DimensionKind::Ordinate { .. }) {
            reads.push(ready.read.origin.clone());
        }
        reads.sort_unstable();
        reads.dedup();
        let members = reads
            .into_iter()
            .map(|said| {
                let set = Text::set(Some(said.as_str()), cap_mm, lettering, &TextStyle::default());
                (said, set)
            })
            .collect();
        let mut drag = DimensionDrag { ready, text, members, grip: Err(String::new()) };
        drag.grip = drag.grip();
        Ok(drag)
    }

    /// `dimension` (this one, perhaps placed elsewhere) laid out as the sheet lays it out, from its
    /// kept read, view place and texts.
    fn laid(&self, dimension: &Dimension) -> Option<OnPaper> {
        let r = &self.ready;
        let set = |said: Option<&str>| match self.members.iter().find(|(text, _)| Some(text.as_str()) == said) {
            Some((_, kept)) => kept.clone(),
            None => Text::set(said, r.text_height_mm, &r.lettering, &TextStyle::default()),
        };
        let text = || self.text.clone();
        let (on, shape) = (&r.on, ShapeNow::shape(r.shape.as_ref()));
        laid_out(
            dimension,
            &r.read,
            &on.frame,
            on.rotation,
            on.breaks.as_ref(),
            on.line_group,
            r.ends,
            r.direction,
            shape,
            r.text_height_mm,
            &set,
            &text,
        )
    }

    /// Where a drag holds it on the sheet as it is laid out now, or why it has nothing to hold, as
    /// inspect's layout says it ([`alone_on_sheet`]). A chain's or a set's texts sit on their members,
    /// so it is held by its line: a chain's shared line, or a baseline set's nearest one (each the
    /// first dimension line it lays out), or the end of an ordinate set's leaders. Anything else is
    /// held by its text's centre.
    fn grip(&self) -> std::result::Result<Drag, String> {
        let centre = self.ready.on.centre;
        let paper = self.laid(&self.ready.dimension).ok_or_else(|| NO_PLACE.to_owned())?;
        alone_scene(&paper, centre, self.ready.on.size)?;
        let first = |role: LineRole| paper.layout.lines.iter().find(|(of, _)| *of == role).map(|(_, line)| line.as_slice());
        let line = match self.ready.dimension.kind {
            DimensionKind::Chain { .. } | DimensionKind::Baseline { .. } => first(LineRole::Dimension).and_then(|line| line.first()),
            DimensionKind::Ordinate { .. } => first(LineRole::Extension).and_then(|line| line.last()),
            _ => {
                let corners = paper.layout.text_boxes.first().ok_or_else(|| "its text has no box on the sheet to move".to_owned())?;
                return Ok(Drag::Text(corners.iter().fold(Vec2::ZERO, |sum, p| sum + *p) * 0.25 + centre));
            }
        };
        line.map(|p| Drag::Line(*p + centre)).ok_or_else(|| "its line has no place on the sheet to move".to_owned())
    }

    /// The offset and text place that move it by `by` on paper from where it is now: its text, by the
    /// drag that `drawing.dimension.edit`'s `text_to_mm` is, or a chain's or a set's line, by the drag
    /// that `line_through_mm` is, which only the way across its line moves ([`DimensionDrag::grip`]).
    /// Refused in the drag's words where it can't go, such as a set's line inside what it measures.
    pub fn place(&self, by: Vec2) -> Result<(f64, TextPlace)> {
        match &self.grip {
            Ok(held) => self.ready.at(held.moved_by(by), Some(&self.text)),
            Err(why) => Err(bad(self.ready.cmd, why.clone())),
        }
    }

    /// It alone on its sheet, moved by `by` ([`DimensionDrag::place`]) and drawn exactly as the sheet
    /// draws it once the move is made: what the window shows while it is dragged. It reads nothing and
    /// sets no text.
    pub fn scene(&self, by: Vec2) -> Result<Scene> {
        let (offset_mm, text) = self.place(by)?;
        let there = Dimension { offset_mm, text, ..self.ready.dimension.clone() };
        let paper = self.laid(&there).ok_or_else(|| bad(self.ready.cmd, NO_PLACE))?;
        alone_scene(&paper, self.ready.on.centre, self.ready.on.size).map_err(|why| bad(self.ready.cmd, why))
    }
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

/// The way a diameter runs as a linear dimension; none for a leader or another kind.
fn linear_of(kind: &DimensionKind) -> Option<LinearDirection> {
    match kind {
        DimensionKind::Radial { linear, .. } => *linear,
        _ => None,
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
        ("text_direction", a.text_direction != b.text_direction),
        ("length_format", a.length_format != b.length_format),
        ("alternate_unit", a.alternate_unit != b.alternate_unit),
        ("tolerance", a.tolerance != b.tolerance),
        ("role", a.role != b.role),
        ("first_end", a.first_end != b.first_end),
        ("second_end", a.second_end != b.second_end),
        ("jogged", a.jogged != b.jogged),
        ("direction", x.0 != y.0),
        ("reading", x.1 != y.1),
        ("other_side", x.2 != y.2),
        ("diameter", x.3 != y.3),
        ("linear", linear_of(&a.kind) != linear_of(&b.kind)),
        ("targets", targets_of(&a.kind) != targets_of(&b.kind)),
    ];
    fields.into_iter().filter(|(_, changed)| *changed).map(|(name, _)| name.to_string()).collect()
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let request: InspectParams = crate::schema::read(INSPECT, p)?;
    answer(s, INSPECT, request.dimension.0)
}

fn snaps(s: &mut Session, p: &Value) -> Result<Value> {
    let request: SnapsParams = crate::schema::read(SNAPS, p)?;
    let id = request.dimension.0;
    let open = s.drawing(SNAPS)?.clone();
    open.dimension(id).ok_or_else(|| no_dimension(SNAPS, id))?;
    // A drag the sheet shows where it goes hasn't moved it: asked where its way so far puts it, placed
    // as `drawing.object.move` places it, on a copy made only then (once a crossing; never at pick-up).
    let moved = match request.by_mm.filter(|&way| way != [0.0, 0.0]) {
        Some([x, y]) => {
            super::drawing_object::check_way(SNAPS, [x, y])?;
            let (offset_mm, text) = DimensionDrag::of(s, &open, id, SNAPS)?.place(Vec2::new(x, y))?;
            let mut copy = (*open).clone();
            if let Some(there) = copy.dimensions.iter_mut().find(|o| o.id == id).map(Arc::make_mut) {
                (there.offset_mm, there.text) = (offset_mm, text);
            }
            Some(copy)
        }
        None => None,
    };
    snaps_of(s, moved.as_ref().unwrap_or(&*open), id)
}

/// What `drawing.dimension.snaps` answers for dimension `id` of `d`, where `d` has it now.
fn snaps_of(s: &Session, d: &Drawing, id: u64) -> Result<Value> {
    let dimension = d.dimension(id).ok_or_else(|| no_dimension(SNAPS, id))?;
    let found = if text_dragged_along_a_line(&dimension.kind) { snaps_on_sheet(s, d, dimension)? } else { None };
    let list = |snaps: &[Snap]| snaps.iter().copied().map(snap_result).collect();
    let reply = SnapsResult {
        dimension: ids::encode(id),
        unit: found.as_ref().map(|f| [f.snaps.unit.x, f.snaps.unit.y]),
        across: found.as_ref().map_or_else(Vec::new, |f| list(&f.snaps.across)),
        along: found.as_ref().map_or_else(Vec::new, |f| list(&f.snaps.along)),
        text_mm: found.as_ref().map(|f| [f.text.x, f.text.y]),
        lines_mm: found.as_ref().map_or_else(Vec::new, |f| ends_mm(&f.lines)),
        extensions_mm: found.as_ref().map_or_else(Vec::new, |f| ends_mm(&f.extensions)),
        reach_mm: found.as_ref().and_then(|f| f.snaps.reach),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// Straight lines as the reply gives them, each its two ends.
fn ends_mm(lines: &[[Vec2; 2]]) -> Vec<[[f64; 2]; 2]> {
    lines.iter().map(|[a, b]| [[a.x, a.y], [b.x, b.y]]).collect()
}

/// Whether a dimension of `kind` has its text dragged along a straight line ([`dragged`]): the
/// kinds that snap.
fn text_dragged_along_a_line(kind: &DimensionKind) -> bool {
    matches!(
        kind,
        DimensionKind::Linear { .. }
            | DimensionKind::Length { .. }
            | DimensionKind::Cylinder { .. }
            | DimensionKind::Silhouettes { .. }
            | DimensionKind::Faces { .. }
            | DimensionKind::FlatDistance { .. }
            | DimensionKind::FlatLength { .. }
    )
}

/// A dimension's snaps, with its text's centre and its dimension line on the sheet as they are now.
struct OnSheet {
    snaps: Snaps,
    text: Vec2,
    lines: Vec<[Vec2; 2]>,
    extensions: Vec<[Vec2; 2]>,
}

/// The snaps of `dimension` of `d` ([`cad_geom::dimension_snap::snaps`]), beside the straight
/// dimension lines of the other dimensions on its sheet: each laid out as the sheet draws it
/// ([`paper_group`]), all read in one pass and each view placed once. None when it isn't laid out
/// (its view isn't drawn, it has no place, or its text waits for a font).
fn snaps_on_sheet(s: &Session, d: &Drawing, dimension: &Dimension) -> Result<Option<OnSheet>> {
    let sheet = d.view(dimension.view).map(|v| v.sheet);
    // A chain's and a baseline set's lines stand beside it too; an ordinate set's leaders run across.
    let lined =
        |kind: &DimensionKind| text_dragged_along_a_line(kind) || matches!(kind, DimensionKind::Chain { .. } | DimensionKind::Baseline { .. });
    let on_sheet: Vec<(u64, u64)> =
        d.dimensions.iter().filter(|o| lined(&o.kind) && d.view(o.view).map(|v| v.sheet) == sheet).map(|o| (o.id, o.view)).collect();
    let read = crate::drawing_view::ViewSessions::new(s)
        .read_on(d, &on_sheet, solidcraft_doc::Document::resolve_dimensions)
        .map_err(|e| bad(SNAPS, e.to_string()))?;
    let fonts = PaperFonts::new(&d.font, &d.language, false);
    let mut views = BTreeMap::new();
    let (mut own, mut others) = (None, Vec::new());
    for (&(id, view), r) in on_sheet.iter().zip(&read) {
        let Some(one) = d.dimension(id) else { continue };
        // A flat pattern's view places what measures its flat body, not the model: as `Ready::of` places it.
        let points_at_model = one.kind.flat_body().is_none();
        let Some(on) = views.entry(view).or_insert_with(|| crate::drawing_view::view_on_sheet(s, d, view, points_at_model, SNAPS).ok()).as_ref()
        else {
            continue;
        };
        let (direction, text_height_mm) = (TextDirection::of(d), crate::drawing_dimension_paper::text_height_mm(d, one));
        let Some(paper) = paper_group(
            one,
            r,
            &on.frame,
            on.rotation,
            on.breaks.as_ref(),
            on.line_group,
            d.dimension_ends(one),
            direction,
            &fonts,
            // Laid out without its view's lines: its extension lines start at the points it measures,
            // which its reach is read from; the outline below gives the part's clearance.
            Default::default(),
            text_height_mm,
        ) else {
            continue;
        };
        // Its straight lines of `role`, each its two ends, moved to its view's centre on the sheet.
        let lines = |role: LineRole| -> Vec<[Vec2; 2]> {
            let of_role = paper.layout.lines.iter().filter(|(of, _)| *of == role);
            of_role.filter_map(|(_, line)| if let &[a, b] = line.as_slice() { Some([a + on.centre, b + on.centre]) } else { None }).collect()
        };
        if id != dimension.id {
            others.extend(lines(LineRole::Dimension));
        } else if !paper.pending {
            let text = paper.layout.text_boxes.first().map(|corners| corners.iter().fold(on.centre, |sum, c| sum + *c * 0.25));
            own = text.map(|text| (lines(LineRole::Dimension), lines(LineRole::Extension), text));
        }
    }
    // The part's visible lines where they stand on the sheet, as its view draws them now: its part
    // offset stands clear of them.
    let shape = own.as_ref().and_then(|_| crate::drawing_scene::view_shape_now(s, d, dimension.view));
    let centre = views.get(&dimension.view).and_then(Option::as_ref).map(|on| on.centre);
    let outline: Vec<Seg2> = match (crate::drawing_scene::ShapeNow::shape(shape.as_ref()).lines, centre) {
        (Some(group), Some(centre)) => {
            let to_sheet = cad_geom::rigid::Rigid2::shifted(centre);
            crate::drawing_dimension_paper::solid_lines(group).map(|seg| to_sheet.seg(seg)).collect()
        }
        _ => Vec::new(),
    };
    // The spacing a set's lines keep at this dimension's text height.
    let spacing = crate::drawing_dimension_paper::stack_mm_for(crate::drawing_dimension_paper::text_height_mm(d, dimension));
    // It stands off the part as far as this drawing places a new dimension.
    let distances = Distances { part_offset: d.dimension_spacing().offset_mm, spacing, gap: GAP_MM };
    Ok(own.and_then(|(lines, extensions, text)| {
        let snaps =
            cad_geom::dimension_snap::snaps(Drawn { line: *lines.first()?, extensions: &extensions, outline: &outline, text }, &others, distances)?;
        Some(OnSheet { snaps, text, lines, extensions })
    }))
}

/// A snap as `drawing.dimension.snaps` answers it.
fn snap_result(snap: Snap) -> SnapResult {
    let (kind, steps, fraction) = match snap.kind {
        SnapKind::PartOffset => ("part_offset", None, None),
        SnapKind::Spacing { steps } => ("spacing", Some(steps), None),
        SnapKind::Fraction { num, den } => ("fraction", None, Some([num, den])),
        SnapKind::Centre => ("centre", None, None),
    };
    SnapResult { at_mm: snap.at, kind: kind.to_string(), steps, fraction }
}

/// Dimension `id` of the open drawing as the model has it now. A value read is kept as its last
/// good one ([`Session::dimension_values`]); with none this session, the file's is its last good one.
fn answer(s: &mut Session, cmd: &str, id: u64) -> Result<Value> {
    answer_with(s, cmd, id, Vec::new())
}

/// [`answer`], with what the command itself has to say, `said`, before its warnings.
fn answer_with(s: &mut Session, cmd: &str, id: u64, said: Vec<String>) -> Result<Value> {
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
    let mut warnings = said;
    warnings.extend(drawn_warning(s, &d, dimension.view, dimension.kind.references()));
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
        followed: r.followed.map(|theirs| FollowedResult {
            tolerance: theirs.tolerance.and_then(|tolerance| serde_json::to_value(tolerance).ok()),
            role: RoleParam::of(theirs.role),
        }),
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
/// no box, and says why. It reads the model as it is evaluated, and its view's lines only for a
/// dimension laid out from them ([`crate::drawing_dimension_paper::reads_view_lines`]), which it lays
/// out without them when they fail, so a view whose lines fail still answers.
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

/// The dimension lines of dimension `id` of `d` as its sheet lays them out, from its view's centre:
/// where a datum feature on it puts its triangle. Or why it has none, none when its status says.
pub(super) fn dimension_lines(s: &Session, d: &Drawing, id: u64) -> std::result::Result<Vec<Vec<Vec2>>, Option<String>> {
    let Some(dimension) = d.dimension(id) else { return Err(None) };
    let read = crate::drawing_view::ViewSessions::new(s)
        .read_on(d, &[(id, dimension.view)], solidcraft_doc::Document::resolve_dimensions)
        .map_err(|e| Some(e.to_string()))?;
    let Some(r) = read.first() else { return Err(None) };
    let (paper, _) = laid_on_sheet(s, d, dimension, r)?;
    if paper.pending {
        return Err(Some(TEXT_WAITS.to_string()));
    }
    Ok(paper.layout.dimension_lines())
}

/// `dimension` of `d`, read as `r`, laid out as the sheet draws it ([`laid_on_sheet`]): its group, its
/// view's centre on the sheet, and the dimension alone on its sheet, moved there, as a scene that
/// passes the paper scene's checks. Or why not ([`layout_on_sheet`] says it), none when its status says.
fn alone_on_sheet(
    s: &Session,
    d: &Drawing,
    dimension: &Dimension,
    r: &Resolved,
) -> std::result::Result<(crate::drawing_dimension_paper::OnPaper, Vec2, Scene), Option<String>> {
    let (paper, on) = laid_on_sheet(s, d, dimension, r)?;
    let alone = alone_scene(&paper, on.centre, on.size).map_err(Some)?;
    Ok((paper, on.centre, alone))
}

/// `dimension` of `d`, read as `r`, laid out as the sheet draws it ([`paper_group`]), and where its
/// view stands on the sheet. Or why not, none when its status says.
fn laid_on_sheet(
    s: &Session,
    d: &Drawing,
    dimension: &Dimension,
    r: &Resolved,
) -> std::result::Result<(crate::drawing_dimension_paper::OnPaper, crate::drawing_view::ViewOnSheet), Option<String>> {
    // The view draws from where the design places its parts, as the sheet does; a dimension reads the
    // same either way, as it reads the model, not the session's moves.
    let on = crate::drawing_view::view_on_sheet(s, d, dimension.view, dimension.kind.flat_body().is_none(), INSPECT)
        .map_err(|why| Some(why.to_string()))?;
    // Its view's lines and centre strokes, as on the sheet: read only for a dimension laid out from them.
    let drawn = if crate::drawing_dimension_paper::reads_view_lines(&dimension.kind) {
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
    Ok((paper, on))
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

/// A copy of `s`, its open drawing with the dimension `params` (as `drawing.dimension.add` takes them)
/// would add, and that dimension's id: what a Dimension tool's preview reads at each step of the pointer.
/// The drawing stays beside the copy, not in its design: a design with another drawing in it is another
/// design, whose bodies would be placed, and its views measured and drawn, again at every step (#32755).
fn previewed(s: &Session, params: &Value) -> Result<(Session, Drawing, u64)> {
    let request: AddParams = crate::schema::read(ADD, params)?;
    let mut copy = s.scratch_for_preview();
    let (mut d, dimension) = new_dimension(&mut copy, request)?;
    let id = dimension.id;
    d.add_dimensions([Arc::new(dimension)]);
    // Refused as adding it is ([`Session::edit_drawing`]).
    d.validate().map_err(|e| bad(ADD, e.to_string()))?;
    Ok((copy, d, id))
}

/// The dimension `params` (as `drawing.dimension.add` takes them) would add, alone on its sheet and
/// drawn exactly as the sheet will draw it once placed: the same group, at the same size, from the
/// same layout. Worked out on a copy of the session ([`previewed`]), so nothing is added, no id taken
/// and no undo step made. What a Dimension tool previews while the dimension follows the pointer.
pub fn preview_scene(s: &Session, params: &Value) -> Result<Scene> {
    let (copy, d, id) = previewed(s, params)?;
    let dimension = d.dimension(id).ok_or_else(|| bad(ADD, "the dimension wasn't added"))?;
    let resolved = crate::drawing_view::ViewSessions::new(&copy)
        .read_on(&d, &[(id, dimension.view)], solidcraft_doc::Document::resolve_dimensions)
        .map_err(|e| bad(ADD, e.to_string()))?;
    let r = resolved.into_iter().next().ok_or_else(|| bad(ADD, "the dimension wasn't read"))?;
    alone_on_sheet(&copy, &d, dimension, &r).map(|(.., scene)| scene).map_err(|why| bad(ADD, why.unwrap_or_else(|| NO_PLACE.to_string())))
}

/// Where the text of the dimension `params` would add snaps, as `drawing.dimension.snaps` answers
/// for it once placed: for a Dimension tool placing it. Worked out on a copy as [`preview_scene`] is,
/// so nothing here changes.
pub fn preview_snaps(s: &Session, params: &Value) -> Result<Value> {
    let (copy, d, id) = previewed(s, params)?;
    snaps_of(&copy, &d, id)
}

/// A line a view draws as the outline (silhouette) of a curved face, read for a Dimension tool: the
/// cylinder the face lies on as the view shows it, and which of its two silhouettes the line is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outline {
    seen: SeenCylinder,
    /// The way from the cylinder's axis to the silhouette picked.
    way: Vec3,
    /// How far, on paper and on the view's own axes, the silhouette lies from the axis.
    offset: Vec2,
}

impl Outline {
    /// From the cylinder's axis to the silhouette picked, in paper mm on the view's own axes: which
    /// side of the cylinder the line is, and where its axis runs beside it.
    pub fn offset(&self) -> Vec2 {
        self.offset
    }

    /// Whether the view shows both of the cylinder's silhouettes on the body's faces: a whole
    /// cylinder, whose diameter one outline gives. A fillet's quarter round shows one.
    pub fn whole(&self) -> bool {
        self.seen.on == [true, true]
    }

    /// The sides `drawing.dimension.add`'s `silhouettes` takes for this outline and `other`, an
    /// outline of another cylinder on the same view, as `between_silhouettes` reads them: near is
    /// the silhouette toward the other cylinder's axis across the view, named on one axis as
    /// [`measure::toward_axis`] names it. The add says why when the two make no distance.
    pub fn sides(&self, other: &Outline) -> Option<[SilhouetteSide; 2]> {
        let toward = measure::toward_axis(self.seen.way, self.seen.cylinder.origin, other.seen.cylinder.origin);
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

/// Which ends of edge `edge` (its index among body `body`'s edges, placed through `path`) a linear
/// dimension on view `view` can measure from, in the order to try them: 0 its start, 1 its end. A
/// detail view measures only from points inside its region (#37054), so an end outside is left out
/// when the other is inside. Both for any other view, and for one that draws the model in another
/// state (exploded, posed, another configuration), where the edge can lie elsewhere.
pub fn ends_to_measure(s: &Session, view: u64, body: &str, edge: usize, path: &[u64]) -> Vec<usize> {
    let inside = || {
        let d = s.drawing(ADD).ok()?;
        let resolved = d.resolve_view(view).ok()?;
        let region = resolved.detail.as_ref()?;
        let mut sessions = crate::drawing_view::ViewSessions::new(s);
        if !std::ptr::eq(sessions.of_view(d, view), s) {
            return None;
        }
        let ends = s.doc.edge_ends(&s.model, &EdgePick::Index { body: body.to_owned(), index: edge }, path).ok()?;
        Some(ends.map(|p| region.contains(resolved.basis.to_local(p))))
    };
    match inside() {
        Some([true, false]) => vec![0],
        Some([false, true]) => vec![1],
        _ => vec![0, 1],
    }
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

/// The outermost point of circle or arc edge `edge` of body `body` (placed through `path`) along
/// `axis`, a direction on view `view`'s own axes: the farthest that way with `high`, else the least
/// far. What a dimension across that edge ends at (#35223). Where the model splits the round into
/// several edges, the point may lie on one that runs on from `edge` round the same circle. `None`
/// when the view can't be placed or none of them reaches that point.
pub fn picked_extreme(s: &Session, view: u64, body: &str, edge: usize, path: &[u64], axis: Vec2, high: bool) -> Option<Vec3> {
    let basis = s.drawing(ADD).ok()?.resolve_view(view).ok()?.basis;
    let along = along_view(&basis, LinearDirection::Along(axis))?;
    let pick = EdgePick::Index { body: body.to_owned(), index: edge };
    s.doc.edge_extreme_point(&s.model, &pick, path, along, if high { Extreme::High } else { Extreme::Low })
}

/// The flat face beside edge `edge` of body `body` that is square to `axis`, a direction on view
/// `view`'s own axes, by its index among the body's faces
/// ([`solidcraft_doc::Document::edge_face_square_to`]).
pub fn picked_face_across(s: &Session, view: u64, body: &str, edge: usize, path: &[u64], axis: Vec2) -> Option<usize> {
    let basis = s.drawing(ADD).ok()?.resolve_view(view).ok()?.basis;
    let along = along_view(&basis, LinearDirection::Along(axis))?;
    let pick = EdgePick::Index { body: body.to_owned(), index: edge };
    s.doc.edge_face_square_to(&s.model, &pick, path, along)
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
    // Its length as the sheet draws it, its way on the view's own axes, whatever its turn on the sheet.
    let on_paper = on.frame.to_paper(c.origin + way * c.radius).dist(on.frame.to_paper(c.origin));
    let offset = cad_geom::sketch::line_direction(Vec2::ZERO, basis.dir_to_local(way))? * on_paper;
    Some(Outline { seen, way, offset })
}

/// How near, in paper mm, a traced edge's projection runs to the outline that hides it: both are the
/// same line or circle, so only rounding lies between them.
const TRACED_MM: f64 = 0.05;
/// How far along the picked stroke from the click the second point a traced edge must pass lies, in
/// paper mm: an edge only crossing the outline there is not the one it traces.
const TRACED_STEP_MM: f64 = 0.5;

/// The edge that the outline of face `face` (named as a picked outline's face is, on body `body`,
/// placed through `path`) traces in view `view` at `point_mm`, a point of the sheet in paper mm from
/// its lower-left corner on the picked `stroke`: of the edges between that face and another, the
/// nearest whose line or circle, as the view draws it (turned, broken or a detail), runs along the
/// stroke there, whether or not the view draws it. Seen square, a fillet is drawn by its outline
/// alone and the edge under it is not (#33115, #33716). `round` asks for a circle or an arc only.
/// None where no edge of the face runs there, such as along a cylinder's whole outline.
#[allow(clippy::too_many_arguments)]
pub fn traced_edge(s: &Session, view: u64, body: &str, face: usize, path: &[u64], stroke: &[Seg2], point_mm: Vec2, round: bool) -> Option<usize> {
    let d = s.drawing(ADD).ok()?;
    let basis = d.resolve_view(view).ok()?.basis;
    let on = crate::drawing_view::view_on_sheet(s, d, view, true, ADD).ok()?;
    // Two points of the picked stroke, from the view's centre as its frame draws them (turned with the
    // view): at the click, and a step along.
    let (seg, t) = stroke
        .iter()
        .map(|seg| (seg, seg.closest_param(point_mm)))
        .min_by(|(a, t), (b, u)| a.point_at(*t).dist(point_mm).total_cmp(&b.point_at(*u).dist(point_mm)))?;
    let length = seg.point_at(0.0).dist(seg.point_at(0.5)) + seg.point_at(0.5).dist(seg.point_at(1.0));
    let step = if length > 0.0 { (TRACED_STEP_MM / length).min(0.5) } else { return None };
    let along = [t, if t < 0.5 { t + step } else { t - step }].map(|t| seg.point_at(t) - on.centre);

    let faced = EdgePick::Index { body: body.to_owned(), index: face };
    let id = d.centre_marks.iter().map(|m| m.id).max().map_or(1, |id| id + 1);
    let mut left = view_break::MAX_CUT_WORK;
    let mut best: Option<(usize, f64)> = None;
    for index in s.doc.face_border_edges(&s.model, &faced, path) {
        let pick = EdgePick::Index { body: body.to_owned(), index };
        // The edge as the frame draws it, unbroken: a straight edge by its ends, a circle by the
        // centre and radius a centre mark on it reads (face on).
        let drawn = match s.doc.edge_line(&s.model, &pick, path) {
            Ok([a, b]) if !round => vec![Seg2::Line { a: on.frame.to_paper(a), b: on.frame.to_paper(b) }],
            Ok(_) => continue,
            Err(_) => {
                let Ok(edge) = s.doc.edge_reference(&s.model, &pick, path) else { continue };
                let mut probe = (**d).clone();
                probe.add_centre_marks([Arc::new(CentreMark { id, view, edge, overshoot_mm: 0.0, end_overshoot_mm: None, along: None })]);
                let Ok(resolved) = s.doc.resolve_centre_marks(&s.model, &probe, &[id]) else { continue };
                let Some(resolved) = resolved.first() else { continue };
                let (Status::Ok, Some(centre), Some(radius)) = (&resolved.status, resolved.centre, resolved.radius_mm) else { continue };
                // An open arc seen at an angle has a centre to mark too, but the view draws it as an
                // ellipse: no outline runs along the circle.
                if resolved.projected_radii_mm.is_none_or(|seen| seen.iter().any(|r| (r - radius).abs() > 1e-6 * radius)) {
                    continue;
                }
                let at = on.frame.to_paper(centre);
                let radius = on.frame.to_paper(centre + basis.x * radius).dist(at);
                [0.0, std::f64::consts::PI].map(|start| Seg2::Arc { center: at, radius, start, sweep: std::f64::consts::PI }).to_vec()
            }
        };
        let drawn = match &on.breaks {
            Some(breaks) => {
                let Ok(cut) = view_break::stroke(&on.frame, breaks, &drawn, TRACED_MM / 2.0, &mut left) else { continue };
                cut.runs.into_iter().flatten().collect()
            }
            None => drawn,
        };
        let gaps = along.map(|p| drawn.iter().map(|seg| seg.point_at(seg.closest_param(p)).dist(p)).fold(f64::INFINITY, f64::min));
        let gap = gaps[0].max(gaps[1]);
        if gap <= TRACED_MM && best.is_none_or(|(_, nearest)| gap < nearest) {
            best = Some((index, gap));
        }
    }
    best.map(|(index, _)| index)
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
