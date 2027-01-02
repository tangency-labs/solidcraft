//! Sketch commands: create/edit/finish sketches, draw curves, constraints and dimensions.

use cad_geom::det::DetMath;
use cad_geom::touch_starts::{line_starts, round_starts};
use cad_values::{Plane, Vec2, Vec3};
use serde_json::{Value, json};
use solidcraft_doc::{FeatureKind, PlaneRef, ProfileSel, expr::Kind};
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{
    Analysis, Budget, ConstraintKind, CurveKind, DrivenReadings, Hold, LinearAxis, PointExprs, Sketch, SolveReport, TwoCircles, axis_supports,
    line_on_support, meets_end_at_an_angle, mirror_target, seed_distance, solve, solve_with,
};

use super::drawing_dimension::tolerance_in;
use super::{CommandSpec, in_sketch};
use crate::params::{bad, bool_, direction2, direction3, expr, move2, num, number_problem, req_expr, req_vec2, str_, string_list, vec2, vec3};
use crate::schema::drawing_dimension::ToleranceParam;
use crate::schema::frame::SketchSolve;
use crate::schema::parameters::WarnedFeature;
use crate::schema::sketch::{
    AxisAlignParams, AxisAlignResult, CoincidentMade, CoincidentParams, CoincidentResult, CollinearParams, ConcentricParams, Constrained,
    ConstraintResult, EditParams, EditResult, EqualMade, EqualParams, EqualResult, ExitParams, FixOutcome, FixParams, FixResult,
    HorizontalVerticalParams, MidpointParams, ParallelParams, PerpendicularParams, SymmetryMode, SymmetryParams, SymmetryResult, TangentMade,
    TangentParams, TangentResult,
};
use crate::schema::sketch_dimension::{
    DimensionResult, DimensionToleranceParams, DimensionToleranceResult, FAR_FORM, RoleParam, SketchDimensionParams,
};
use crate::schema::sketch_dimensioned::{DrawDimensionedParams, DrawDimensionedResult};
use crate::schema::sketch_session::{
    Activated, Attachment, BrokenLink, CONSTRUCTION_IDS_FORM, ChainParams, ChainResult, ConstructionParams, ConstructionResult, CreateParams,
    CreateResult, CurveGroupKind, DeleteParams, DeleteResult, DetachPointParams, DetachPointResult, DimensionTextParams, DimensionTextResult,
    DragEndParams, DragEndResult, DragParams, DragResult, Frame, MovePointParams, MovePointResult, MovePointsParams, MovePointsResult, MovedPoint,
    OptionsParams, OptionsReply, OptionsResult, SetColorParams, SetColorResult, SketchOptions, SolveParams, SolveResult, UnlinkCurveGroupParams,
    UnlinkCurveGroupResult,
};
use crate::schema::sketch_shapes::{
    ArcCenterPointParams, ArcThreePointParams, CenterArcResult, CircleCenterParams, CircleThreePointParams, CircleTwoPointParams, Created,
    DrawResult, EdgeCenterRectCorners, EdgeCenterRectResult, EdgeCenterRectSides, LineParams, PointParams, PointResult, PolygonCircumscribedParams,
    PolygonEdgeParams, PolygonInscribedParams, PolygonResult, RectCenterParams, RectCorners, RectEdgeCenterParams, RectResult, RectRoundedParams,
    RectSides, RectThreePointParams, RectTwoPointParams, RoundedRectResult, SlotCenterToCenterParams, SlotOverallParams,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Sel, Session, SketchEntry, Snapshot};
use solidcraft_sketch::DimensionRole;
use solidcraft_sketch::tolerance::check_annotation;

#[path = "sketch_dimensioned.rs"]
mod dimensioned;
#[path = "sketch_drag.rs"]
mod drag;
#[path = "sketch_face.rs"]
pub(super) mod face;
use super::sketch_store;
pub use dimensioned::dimension_roles;
use dimensioned::draw as draw_dimensioned;
use drag::drag_entity;

/// The `connect` parameter every drawing command takes (see `connect_points_except`).
macro_rules! connect_doc {
    () => {
        "; connect?: bool (default true: a new point landing exactly on an existing point, the origin too, is joined to it: merged into it when neither point is special (the origin, linked, fixed, placed by or named in expressions, owned by a pattern or offset), otherwise made coincident with it; a point placed by expressions is not joined; `sketch.point` with an `id` keeps its point and makes it coincident)"
    };
}

macro_rules! model_operand_doc {
    () => {
        "; any of them may be a model edge {edge: [x,y,z], body?} or vertex {vertex: [x,y,z], body?}, projected into the sketch first (reported in created)"
    };
}

/// The `if_redundant` option and the redundancy fields of the reply that the constraint commands share.
macro_rules! redundant_doc {
    () => {
        "; if_redundant?: \"refuse\" (in any case) turns away a constraint the sketch already determines. Without it the constraint is kept, and the reply adds redundant: true and determined_by: the constraints that determine it, as \"id (Name)\". A constraint on drawn 3D geometry is not checked"
    };
}

const CREATE_CONTRACT: TypedContract<CreateParams> = TypedContract::new();
const CONSTRUCTION_CONTRACT: TypedContract<ConstructionParams> = TypedContract::new();
const DELETE_CONTRACT: TypedContract<DeleteParams> = TypedContract::new();
const DETACH_POINT_CONTRACT: TypedContract<DetachPointParams> = TypedContract::new();
const UNLINK_CURVE_GROUP_CONTRACT: TypedContract<UnlinkCurveGroupParams> = TypedContract::new();
const MOVE_POINT_CONTRACT: TypedContract<MovePointParams> = TypedContract::new();
const MOVE_POINTS_CONTRACT: TypedContract<MovePointsParams> = TypedContract::new();
const DRAG_CONTRACT: TypedContract<DragParams> = TypedContract::new();
const DRAG_END_CONTRACT: TypedContract<DragEndParams> = TypedContract::new();
const DIMENSION_TEXT_CONTRACT: TypedContract<DimensionTextParams> = TypedContract::new();
const DIMENSION_TOLERANCE_CONTRACT: TypedContract<DimensionToleranceParams> = TypedContract::new();
const OPTIONS_CONTRACT: TypedContract<OptionsParams> = TypedContract::new();
const SET_COLOR_CONTRACT: TypedContract<SetColorParams> = TypedContract::new();
const CHAIN_CONTRACT: TypedContract<ChainParams> = TypedContract::new();
const SOLVE_CONTRACT: TypedContract<SolveParams> = TypedContract::new();
const DRAW_DIMENSIONED_CONTRACT: TypedContract<DrawDimensionedParams> = TypedContract::new();
const EDIT_CONTRACT: TypedContract<EditParams> = TypedContract::new();
const EXIT_CONTRACT: TypedContract<ExitParams> = TypedContract::new();
const HORIZONTAL_VERTICAL_CONTRACT: TypedContract<HorizontalVerticalParams> = TypedContract::new();
const AXIS_ALIGN_CONTRACT: TypedContract<AxisAlignParams> = TypedContract::new();
const COINCIDENT_CONTRACT: TypedContract<CoincidentParams> = TypedContract::new();
const TANGENT_CONTRACT: TypedContract<TangentParams> = TypedContract::new();
const EQUAL_CONTRACT: TypedContract<EqualParams> = TypedContract::new();
const PARALLEL_CONTRACT: TypedContract<ParallelParams> = TypedContract::new();
const PERPENDICULAR_CONTRACT: TypedContract<PerpendicularParams> = TypedContract::new();
const FIX_CONTRACT: TypedContract<FixParams> = TypedContract::new();
const MIDPOINT_CONTRACT: TypedContract<MidpointParams> = TypedContract::new();
const CONCENTRIC_CONTRACT: TypedContract<ConcentricParams> = TypedContract::new();
const COLLINEAR_CONTRACT: TypedContract<CollinearParams> = TypedContract::new();
const SYMMETRY_CONTRACT: TypedContract<SymmetryParams> = TypedContract::new();
const LINE_CONTRACT: TypedContract<LineParams> = TypedContract::new();
const POINT_CONTRACT: TypedContract<PointParams> = TypedContract::new();
const DIMENSION_CONTRACT: TypedContract<SketchDimensionParams> = TypedContract::new();
const CIRCLE_CENTER_CONTRACT: TypedContract<CircleCenterParams> = TypedContract::new();
const CIRCLE_TWO_POINT_CONTRACT: TypedContract<CircleTwoPointParams> = TypedContract::new();
const CIRCLE_THREE_POINT_CONTRACT: TypedContract<CircleThreePointParams> = TypedContract::new();
const ARC_THREE_POINT_CONTRACT: TypedContract<ArcThreePointParams> = TypedContract::new();
const SLOT_CENTER_TO_CENTER_CONTRACT: TypedContract<SlotCenterToCenterParams> = TypedContract::new();
const SLOT_OVERALL_CONTRACT: TypedContract<SlotOverallParams> = TypedContract::new();
const ARC_CENTER_POINT_CONTRACT: TypedContract<ArcCenterPointParams> = TypedContract::new();
const RECT_TWO_POINT_CONTRACT: TypedContract<RectTwoPointParams> = TypedContract::new();
const RECT_THREE_POINT_CONTRACT: TypedContract<RectThreePointParams> = TypedContract::new();
const RECT_ROUNDED_CONTRACT: TypedContract<RectRoundedParams> = TypedContract::new();
const RECT_CENTER_CONTRACT: TypedContract<RectCenterParams> = TypedContract::new();
const RECT_EDGE_CENTER_CONTRACT: TypedContract<RectEdgeCenterParams> = TypedContract::new();
const POLYGON_INSCRIBED_CONTRACT: TypedContract<PolygonInscribedParams> = TypedContract::new();
const POLYGON_CIRCUMSCRIBED_CONTRACT: TypedContract<PolygonCircumscribedParams> = TypedContract::new();
const POLYGON_EDGE_CONTRACT: TypedContract<PolygonEdgeParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("sketch.create", "Create Sketch", crate::checked!("sketch.create", create_sketch)).begins_edit()
        .at("SOLID", "CREATE")
        .icon("sketch")
        .from_selection(super::model_selection::sketch_plane)
        .contract(&CREATE_CONTRACT)
        .output(output_schema_for::<CreateResult>)
        .params("plane: XY|XZ|YZ (sketch x, y along world +X, +Y on XY; +X, -Z on XZ; +Y, +Z on YZ) | construction plane name or id | {origin?: [x,y,z] in mm, default [0,0,0], each a number or a length expression (an origin whose expressions name parameters is kept, and the sketch follows them when they change), x_dir, y_dir} (in world coordinates unless frame says otherwise; a named plane is the active component's own) | {face: [world x,y,z], body?: exact world body, index?: face index, path?: complete occurrence ids, fixed?: bool}; new face attachments require a unique certified source (a flat face of a sheet metal body attaches to its panel instead, in the flat pattern's coordinates), fixed:true explicitly freezes the selected plane; attachment?: {origin?: point ref, along?: line ref or toward?: point ref, axis?: x|y, offset?: [dx,dy,dz], rotation?: [rx,ry,rz]} in local axes after flip; offset?: expr, flip?: bool | \"x\" | \"y\" (not on a face: sketch the plane from its other side, so the normal and the default extrude direction are reversed; a half turn about the plane's own x or y axis, true picks the one keeping the sketch's y axis upward; offset still moves along the unflipped normal), frame?: world (default) | component (which coordinates an explicit plane is in; the reply's `frame` says which, with a `note` when the active component is moved or turned), view?: open Model view id (defaults to focused or most recent Model), project_edges?: bool, activate_part?: bool (default false; on a face of a body of another component than the active one: activate that component at the picked placement first, as component.activate would, and make the sketch there; it stays active afterwards and the reply's `activated` names it), name?. The new sketch is left open for editing: the drawing commands work in it until sketch.finish or sketch.cancel"),
    CommandSpec::new("sketch.edit", "Edit Sketch", crate::checked!("sketch.edit", edit_sketch)).begins_edit()
        .noundo().icon("sketch")
        .contract(&EDIT_CONTRACT).output(output_schema_for::<EditResult>)
        .params("sketch: id or name; view?: open Model view id; restore_marker?: nonnegative timeline position, null (end) or false. A position or null: temporarily roll to this sketch and restore that position on Finish or Cancel; Finish groups the edit into one Undo step. Omitted: the same with the current position when features come after the sketch, so they rebuild once at Finish rather than after every sketch command. false: leave the timeline in place (later features rebuild after every sketch command)"),
    CommandSpec::new("sketch.finish", "Finish Sketch", crate::checked!("sketch.finish", finish_sketch))
        .in_sketch_part()
        .at("SKETCH", "FINISH SKETCH").icon("finish").enabled(super::has_sketch_edit).noundo()
        .contract(&EXIT_CONTRACT).output(output_schema_for::<crate::schema::drawing_sketch::FinishResult>)
        .params("restore_marker?: bool (default true); false transfers the temporary marker directly to another editor without rebuilding the intervening timeline. A model sketch reports features that worked before the edit and now fail in `failing`, and in `warnings` the features whose warning the edit gave, changed or ended, as {feature, warning}: the warning now, null when it ended"),
    CommandSpec::new("sketch.cancel", "Cancel Sketch", crate::checked!("sketch.cancel", cancel_sketch))
        .in_sketch_part()
        .at("SKETCH", "FINISH SKETCH")
        .icon("sketch_cancel")
        .enabled(super::has_sketch_edit)
        .contract(&EXIT_CONTRACT).output(output_schema_for::<crate::schema::drawing_sketch::CancelResult>)
        .params("Leaves the sketch without keeping what changed since it was created or opened for editing: the design goes back to how it was then (a new sketch is removed), as one step that Undo brings back. Refused when the undo history no longer leads back to that point (use Finish Sketch instead: it leaves the sketch as it is now, and removes one opened in the window that has nothing in it). restore_marker?: bool (default true); false transfers the temporary marker to another editor"),
    CommandSpec::new("sketch.line", "Line", crate::checked!("sketch.line", draw_line))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("line")
        .key("L")
        .enabled(in_sketch)
        .contract(&LINE_CONTRACT)
        .output(output_schema_for::<DrawResult>)
        .params(concat!("points: [[x,y] | \"l1.end\" | {at, ref}…] (x and y each a number or an expression over the design's parameters and the sketch's other points (\"p1.x\"), \"W / 2\": such a point is fixed where it comes to and follows the parameters, while text naming no parameter, such as \"5\", is just that number, in the design's length unit (a JSON number is mm), and does not itself fix the point; likewise wherever a point argument also takes a point id), closed?: bool, construction?: bool, ids?: [..], infer?: bool (add horizontal/vertical)", sketch_target_doc!(), connect_doc!(), created_doc!())),
    CommandSpec::new("sketch.draw.dimensioned", "Draw Dimensioned Sketch Geometry", crate::checked!("sketch.draw.dimensioned", draw_dimensioned)).in_sketch_part().icon("dimension")
        .enabled(in_sketch)
        .contract(&DRAW_DIMENSIONED_CONTRACT)
        .output(output_schema_for::<DrawDimensionedResult>)
        .params(concat!("command: sketch creation command, params: object, dimensions: object of role to numeric or expression value, or `name = expression` (also `#name = expression`), which defines the user parameter `name` as sketch.dimension does (the reply's `defined` lists the names) (optional with as_drawn or locate), as_drawn?: bool (also dimension every other role of the shape at its size as drawn; a radius or diameter given takes the place of the other, as an edge polygon's side length does its radius, a circle otherwise takes its diameter, and a size the sketch already determines, such as the angle of a line inferred horizontal, is left out), locate?: bool (then place the shape from the sketch origin until nothing of it is left free: horizontal and vertical distances from the origin to its points, centres first, each kept only where it removes freedom, so a shape anchored to the origin or to placed geometry gets none; a point on an axis goes onto that axis instead of a 0 distance; the reply's located lists them); creates geometry and all driving dimensions atomically in one undo step", created_doc!())),
    CommandSpec::new("sketch.rectangle.two_point", "2-Point Rectangle", crate::checked!("sketch.rectangle.two_point", rect_two_point))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("rect")
        .key("R")
        .enabled(in_sketch)
        .contract(&RECT_TWO_POINT_CONTRACT)
        .output(output_schema_for::<RectResult>)
        .params(concat!("p0, p1: opposite corners [x,y] (a coordinate may be an expression over the design's parameters and the sketch's other points (\"p1.x\"): the corner is fixed and follows them; text naming no parameter, such as \"5\", is just that number, in the design's length unit (a JSON number is mm), and does not itself fix the corner), or a snap that holds the corner there, as `sketch.point` takes one: \"mid:<line>\", \"on:<curve>:x,y\", \"x:<a>+<b>:x,y\", \"vertex:x,y,z\", {vertex: [x,y,z]} or {on_edge: [x,y,z]} of the model; equal?: bool (default false; use the larger corner extent to place a square and keep adjacent sides equal); construction?; rotatable?: bool (hold the sides parallel and perpendicular with only the bottom horizontal, so deleting that constraint lets the rectangle turn; default false: each side horizontal or vertical). Returns sides {bottom, right, top, left} (line ids) and corners {bottom_left, bottom_right, top_right, top_left} (point ids)", sketch_target_doc!(), connect_doc!(), created_doc!())),
    CommandSpec::new("sketch.rectangle.three_point", "3-Point Rectangle", crate::checked!("sketch.rectangle.three_point", rect_three_point))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("rect3")
        .enabled(in_sketch)
        .contract(&RECT_THREE_POINT_CONTRACT)
        .output(output_schema_for::<DrawResult>)
        .params(concat!("p0, p1: first edge; p2: point on the opposite edge; equal?: bool (default false; keep the first edge's length and direction, use p2 to choose the square's side, and keep adjacent sides equal); construction?: bool", sketch_target_doc!(), connect_doc!(), created_doc!())),
    CommandSpec::new("sketch.rectangle.rounded", "Rounded Rectangle", crate::checked!("sketch.rectangle.rounded", rect_rounded))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("rect_rounded")
        .enabled(in_sketch)
        .contract(&RECT_ROUNDED_CONTRACT)
        .output(output_schema_for::<RoundedRectResult>)
        .params(concat!("p0, p1: opposite corners [x,y] (a coordinate may be an expression over the design's parameters and the sketch's other points (\"p1.x\"): the corner is fixed and follows them, as in `sketch.rectangle.two_point`; text naming no parameter, such as \"5\", is just that number, in the design's length unit (a JSON number is mm), and does not itself fix the corner); radius: expr (the corner radius, less than half the shorter side); equal?: bool (default false; use the larger corner extent to place a square before checking the radius, and keep adjacent straight sides equal after rounding); construction?. A 2-point rectangle whose four corners are filleted alike: one radius dimension (`param`), the other arcs equal to it. Returns sides {bottom, right, top, left} (line ids) and arcs (the corner arcs: bottom-left, bottom-right, top-right, top-left), diagonal (construction, between the bottom-left and top-right arc centres) and centre (the point held at its midpoint)", sketch_target_doc!(), connect_doc!(), created_doc!())),
    CommandSpec::new("sketch.rectangle.center", "Center Rectangle", crate::checked!("sketch.rectangle.center", rect_center))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("rect_center")
        .enabled(in_sketch)
        .contract(&RECT_CENTER_CONTRACT)
        .output(output_schema_for::<RectResult>)
        .params(concat!("center, corner: [x,y] (a coordinate may be an expression over the design's parameters and the sketch's other points (\"p1.x\"): the point is fixed and follows them; text naming no parameter, such as \"5\", is just that number, in the design's length unit (a JSON number is mm), and does not itself fix the point), or a snap that holds the point there, as `sketch.point` takes one: \"mid:<line>\", \"on:<curve>:x,y\", \"x:<a>+<b>:x,y\", \"vertex:x,y,z\", {vertex: [x,y,z]} or {on_edge: [x,y,z]} of the model; equal?: bool (default false; use the larger centre-to-corner extent to place a square and keep adjacent sides equal); construction?: bool; rotatable?: bool (as in `sketch.rectangle.two_point`). Returns sides {bottom, right, top, left} (line ids) and corners {bottom_left, bottom_right, top_right, top_left} (point ids)", sketch_target_doc!(), connect_doc!(), created_doc!())),
    CommandSpec::new("sketch.rectangle.edge_center", "Edge Center Rectangle", crate::checked!("sketch.rectangle.edge_center", rect_edge_center))
        .at("SKETCH", "CREATE")
        .icon("rect_edge_center")
        .enabled(in_sketch)
        .contract(&RECT_EDGE_CENTER_CONTRACT)
        .output(output_schema_for::<EdgeCenterRectResult>)
        .params(concat!("anchor: [x,y], a point id or \"mid:<line>\" (the midpoint of one edge); corner: [x,y] (a corner of the opposite edge); orientation of the anchored edge, one of direction: [dx,dy] | line: curve id (parallel to it) | none when anchor is \"mid:<line>\" (that line's direction); construction?: bool. The rectangle extends from the anchor toward the corner: its width is the corner's distance from the anchored edge, its half-length the corner's offset along the edge. Returns sides {anchor, side_a, far, side_b} (line ids) and corners {anchor_start, anchor_end, far_end, far_start} (point ids)", sketch_target_doc!(), connect_doc!(), created_doc!())),
    CommandSpec::new("sketch.circle.center", "Center Diameter Circle", crate::checked!("sketch.circle.center", circle_center))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("circle")
        .key("C")
        .enabled(in_sketch)
        .contract(&CIRCLE_CENTER_CONTRACT)
        .output(output_schema_for::<DrawResult>)
        .params(concat!(
            "center: [x,y] or point ref (a coordinate may be an expression over the design's parameters and the sketch's other points (\"p1.x\"): the centre is fixed and follows them; text naming no parameter, such as \"5\", is just that number, in the design's length unit (a JSON number is mm), and does not itself fix the centre), radius | diameter: number or expression (an expression naming a parameter is a dimension driven by it; with `through` a point ref, that and the point both fix the radius); through?: point ref (a point the circle passes through, kept on it: where the tool's second click snapped); construction?: bool",
            sketch_target_doc!(),
            connect_doc!(),
            created_doc!()
        )),
    CommandSpec::new("sketch.circle.two_point", "2-Point Circle", crate::checked!("sketch.circle.two_point", circle_two))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("circle2")
        .enabled(in_sketch)
        .contract(&CIRCLE_TWO_POINT_CONTRACT)
        .output(output_schema_for::<DrawResult>)
        .params(concat!("p0, p1: diameter ends (a coordinate may be an expression over the design's parameters, such as [\"-L/4\", 0]: the ends are then points of their own on a construction diameter, fixed where the parameters put them, and the circle follows them); construction?: bool", sketch_target_doc!(), connect_doc!(), created_doc!())),
    CommandSpec::new("sketch.circle.three_point", "3-Point Circle", crate::checked!("sketch.circle.three_point", circle_three))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("circle3")
        .enabled(in_sketch)
        .contract(&CIRCLE_THREE_POINT_CONTRACT)
        .output(output_schema_for::<DrawResult>)
        .params(concat!("p0, p1, p2: [x,y] or point ref (a referenced point stays on the circle); construction?: bool", sketch_target_doc!(), connect_doc!(), created_doc!())),
    CommandSpec::new("sketch.arc.three_point", "3-Point Arc", crate::checked!("sketch.arc.three_point", arc_three)).in_sketch_part().at("SKETCH", "CREATE").icon("arc3").enabled(in_sketch).contract(&ARC_THREE_POINT_CONTRACT).output(output_schema_for::<DrawResult>).params(concat!("start, end, through: [x,y] or point ref (a referenced through point stays on the arc); construction?: bool", sketch_target_doc!(), connect_doc!(), created_doc!())),
    CommandSpec::new("sketch.arc.center_point", "Center Point Arc", crate::checked!("sketch.arc.center_point", arc_center))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("arc_center")
        .enabled(in_sketch)
        .contract(&ARC_CENTER_POINT_CONTRACT)
        .output(output_schema_for::<CenterArcResult>)
        .params(concat!("center, start, end (only its direction from center counts: the arc keeps the radius of start, the reply's end says where it stops, and \"<arc id>.end\" starts the next curve there; counter-clockwise from start; clockwise?: bool for clockwise) | center, start, sweep: signed degrees (with end: it must lie on the sweep's ray, within 1e-3 rad, else refused; clockwise: true beside a positive sweep is refused, clockwise: false beside a negative sweep is accepted and ignored); construction?: bool", sketch_target_doc!(), connect_doc!(), created_doc!())),
    CommandSpec::new("sketch.polygon.inscribed", "Inscribed Polygon", crate::checked!("sketch.polygon.inscribed", polygon_inscribed))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("polygon")
        .enabled(in_sketch)
        .contract(&POLYGON_INSCRIBED_CONTRACT)
        .output(output_schema_for::<PolygonResult>)
        .params(concat!("center (a coordinate may be an expression over the design's parameters, such as [\"-L/4\", 0]: the point is then fixed and follows them), radius (to vertices), sides, angle?: deg", sketch_target_doc!(), connect_doc!(), created_doc!())),
    CommandSpec::new("sketch.polygon.circumscribed", "Circumscribed Polygon", crate::checked!("sketch.polygon.circumscribed", polygon_circumscribed))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("polygon_circumscribed")
        .enabled(in_sketch)
        .contract(&POLYGON_CIRCUMSCRIBED_CONTRACT)
        .output(output_schema_for::<PolygonResult>)
        .params(concat!("center (a coordinate may be an expression over the design's parameters, such as [\"-L/4\", 0]: the point is then fixed and follows them), radius | diameter (to edge midpoints): number or expression (an expression naming a parameter is a dimension driven by it, so the polygon follows the parameter; on a sheet sketch the dimension keeps the expression and reads source parameters without defining any), sides: number or expression (read when drawn, it does not follow a later change), angle?: deg", sketch_target_doc!(), connect_doc!(), created_doc!())),
    CommandSpec::new("sketch.polygon.edge", "Edge Polygon", crate::checked!("sketch.polygon.edge", polygon_edge))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("polygon_edge")
        .enabled(in_sketch)
        .contract(&POLYGON_EDGE_CONTRACT)
        .output(output_schema_for::<PolygonResult>)
        .params(concat!("p0, p1: one edge, sides", sketch_target_doc!(), connect_doc!(), created_doc!())),
    CommandSpec::new("sketch.slot.center_to_center", "Center to Center Slot", crate::checked!("sketch.slot.center_to_center", slot_c2c))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("slot")
        .enabled(in_sketch)
        .contract(&SLOT_CENTER_TO_CENTER_CONTRACT)
        .output(output_schema_for::<crate::schema::sketch_shapes::SlotResult>)
        .params(concat!("p0, p1: arc centres (a coordinate may be an expression over the design's parameters, such as [\"-L/4\", 0]: the point is then fixed and follows them) (the first arc in the returned curves is at the p1 end, the second at the p0 end), width: number or expression (an expression naming a parameter is a dimension driven by it); returns centre_line (construction, between the arc centres) and middle (the point held at its midpoint)", sketch_target_doc!(), connect_doc!(), created_doc!())),
    CommandSpec::new("sketch.slot.overall", "Overall Slot", crate::checked!("sketch.slot.overall", slot_overall))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("slot_overall")
        .enabled(in_sketch)
        .contract(&SLOT_OVERALL_CONTRACT)
        .output(output_schema_for::<crate::schema::sketch_shapes::SlotResult>)
        .params(concat!("p0, p1: overall ends (always kept as outer end points at each cap's midpoint; a coordinate typed as an expression over the design's parameters, such as [\"-L/4\", 0], fixes that point so it follows them) (the first arc in the returned curves is at the p1 end, the second at the p0 end), width: number or expression (an expression naming a parameter is a dimension driven by it); returns centre_line (construction, between the outer ends) and middle (the point held at its midpoint)", sketch_target_doc!(), connect_doc!(), created_doc!())),
    CommandSpec::new("sketch.point", "Point", crate::checked!("sketch.point", draw_point)).in_sketch_part().at("SKETCH", "CREATE").icon("point").enabled(in_sketch).contract(&POINT_CONTRACT).output(output_schema_for::<PointResult>).params(concat!("point: [x,y] (each a number or an expression over the design's parameters and the sketch's other points (\"p1.x\"): the point is then fixed where it comes to and follows them; text naming no parameter, such as \"5\", is just that number, in the design's length unit (a JSON number is mm), and does not itself fix the point) or a snap: \"mid:<line>\" (held at the line's midpoint), \"on:<curve>:x,y\" (on the curve near x,y), \"x:<a>+<b>:x,y\" (at the crossing of two curves near x,y), {vertex: [x,y,z]} or {on_edge: [x,y,z]} of the model; id? (an id naming a point already fixed or placed by expressions puts that point at `point`, keeping its id and constraints)", sketch_target_doc!(), connect_doc!(), created_doc!())),
    CommandSpec::new("sketch.dimension", "Sketch Dimension", crate::checked!("sketch.dimension", dimension))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("dimension")
        .key("D")
        .enabled(in_sketch)
        .contract(&DIMENSION_CONTRACT)
        .output(output_schema_for::<DimensionResult>)
        .params(concat!(
        "entities: [refs] (3D sketch geometry too, #10608: a drawn 3D line for its length, two 3D points such as \"w1.start\" for their distance, with type distance_x / distance_y / distance_z for the run along an axis, a point and a straight line for the distance from the line (either one may be 2D or an included model point or edge), two drawn 3D lines for the angle between them, a drawn 3D arc for its radius, or with type diameter or arc_length for that, two points one of them an included model point or a 2D point, a 3D point and a plane (xy / yz / xz, a construction plane's name, or {face: [x,y,z], body?} on a planar model face) for its distance from the plane (keeping the side it is on), a drawn 3D line and a plane for its angle to the plane (0 to 90°); driven and value work as below; a line midpoint is \"mid:line_id\"; a model edge or vertex, {edge: [x,y,z], body?} or {vertex: [x,y,z], body?}, is projected into the sketch first and measured there: a point against the projected edge measures the distance to it), type?: auto|distance|aligned|offset|horizontal|distance_x|vertical|distance_y|length|radius|diameter|major|minor|angle|sweep|arc_length|overall_length (aligned and offset are distance; sweep: an arc's angle; overall_length: two arc caps, their centre distance plus both radii), orientation?: aligned|horizontal|vertical (with type auto or distance: measure that way wherever text_at is), value?: number or expression (default: current; a bare number is in the design's units, e.g. 2 means 2 in in an inch design; give a unit such as \"50 mm\" to override), or `name = expression` (e.g. \"width = 40\"; also `#name = expression`), which adds the user parameter `name` with that expression and dimensions with `name` (refused when the name is taken or reserved; the reply's `defined` names it); text_at?: [x, y]; text_offset?: [x, y], where the text goes in the form the dimension stores it (relative to the dimension, as the Dimension tool's automatic placement sends it): kept as given, where text_at's place would be converted against the sketch as the command leaves it, so it holds when a first dimension scales the sketch; text_at still chooses what is measured. driven?: bool (default false; true places a driven (reference) dimension, which measures, constrains nothing and takes no value); name?: with driven, a read-only parameter that holds the measured value (trimmed; refused when the name is taken or not valid); tolerance?: {plus, minus} or {upper, lower} in the design's units (degrees for an angle), or {fit: \"H7\"}; refused in a 3D sketch. Two points or a line off the axes: with auto, text_at across from them (between the perpendiculars through them, or a tenth of their distance past) is the distance between them; pulled further past an end, up or down from it horizontal, sideways vertical. Two midpoints: placing text above or below their bounding box measures horizontally, beside it vertically, anywhere else (inside it or past its corners) the distance between them. Two 2D lines: value can also be a signed diameter taper ratio such as 1:10 or -1:10 (diameter change : axial run). An axis, centerline or construction line is the reference in that order, otherwise pick the reference first. Positive turns counterclockwise. For ordinary angles, the angle between them (acute, or 180° − it when the value is nearer that) unless text_at picks a sector. A line and a circle or arc: the distance from the line to its edge (the gap, or how far the edge reaches past a line that cuts it; 0 is tangent); dimension the centre point for the distance to the centre. far?: [refs] of circles or arcs among the entities (an id, or a model edge as entities names it) to measure to their far edge, the side facing away from the other entity (#26202): from a line, the distance to the far edge; from a point, the distance to the far edge, across the centre; between two circles, the far edge of each one named (both: the overall extent, centre distance plus both radii); a slot's two caps both named: its overall length. A point and a circle or arc: the distance from the point to its edge (or how far within it a point inside lies), along the radius through the point, or along x or y with type horizontal or vertical (to its leftmost or rightmost point, or its lowest or highest: the one on the point's side of the centre, with far the other one); with auto, text_at chooses as for two points. Two circles or arcs: the gap between their edges (or how far they overlap when they cross, or the narrowest gap between them when one lies inside the other), or the centre-to-centre distance when they are the two caps of a slot; along the line through their centres, or along x or y with type horizontal or vertical (between their leftmost and rightmost points, or their lowest and highest, with the same edges); with auto, text_at chooses as for two points, the circles' reach (their centres and measured edges) standing for the points: across from it aligned, pulled past an end up or down horizontal, sideways vertical. An ellipse: a half-axis, the distance from the centre to an axis end (major or minor; with auto, text_at pulled across the major axis gives the major half-axis, pulled out past an end of it the minor one, the minor without text_at; previous_axis?: major|minor, the half-axis an earlier placement chose, kept while text_at is near the boundary between them; the reply's axis names the one chosen; with auto, when a driving dimension already holds one half-axis (or its whole axis), the other one, wherever text_at is; without its major axis line the major half-axis goes to the ellipse's own major end, without its minor axis line the minor half-axis is the minor radius); any other type, radius among them, the minor radius; an ellipse's axis line with auto: its length, the whole axis, wherever text_at is; half_axes?: bool (default true; false: with auto, the minor radius wherever text_at is, as before half-axes, which the Dimension tool sends with Draw ellipses with their axes off). An arc and one of its end points: the arc's length (type arc_length does it from the arc alone). A dimension the sketch already determines is refused (naming what determines it); if_redundant?: \"driven\" places it as a driven (reference) dimension instead. scale_sketch?: bool (the dimension tool sends the Sketch preference, on by default): when this is the sketch's first length dimension and nothing in the sketch fixes a size (no other driving length dimension, nothing fixed or projected), the whole sketch scales to the value instead of distorting: about the origin when the drawing is tied to it (joined to the origin, or constrained to a sketch axis), otherwise about the middle of the drawing, so it stays where it was drawn (#11043); scale_about_origin?: bool (default false; the dimension tool sends the Sketch preference) scales about the origin always, as before #11043. Returns measured in unit (mm or deg); param: the parameter that holds the value (for a driven dimension, its name, or null); driven: true for a driven dimension; type; expression: a driving dimension's value as stored; scaled: the factor when the sketch was scaled; axis: an ellipse's half-axis; defined; redundant: true when if_redundant placed it as driven, and in a 2D sketch determined_by: the constraints that determine it, as \"id (Name)\"; constraint: a 3D sketch dimension's id",
        sketch_target_doc!(),
    )),
    CommandSpec::new("sketch.constraint.horizontal_vertical", "Horizontal/Vertical", crate::checked!("sketch.constraint.horizontal_vertical", c_horizontal_vertical))
        .in_sketch_part()
        .at("SKETCH", "CONSTRAINTS")
        .icon("c_hv")
        .enabled(in_sketch)
        .from_selection(super::sketch_selection::horizontal_vertical)
        .contract(&HORIZONTAL_VERTICAL_CONTRACT)
        .output(output_schema_for::<AxisAlignResult>)
        .params(concat!("line: id | points: [refs] (2 to 200 distinct point ids or {midpoint: line_id}; each point after the first is aligned with the first in one undo step; accepted midpoints reuse or create a point with a Midpoint constraint); mode?: horizontal|vertical (default: the nearer axis of the first two points, used for the whole list); for more than two points, redundant and determined_by in the reply describe only the first pair", sketch_target_doc!(), redundant_doc!())),
    CommandSpec::new("sketch.constraint.coincident", "Coincident", crate::checked!("sketch.constraint.coincident", c_coincident))
        .in_sketch_part()
        .at("SKETCH", "CONSTRAINTS")
        .icon("c_coincident")
        .enabled(in_sketch)
        .from_selection(super::sketch_selection::coincident)
        .contract(&COINCIDENT_CONTRACT)
        .output(output_schema_for::<CoincidentResult>)
        .params(concat!("a, b: points (or a line's middle as {midpoint: line}, which becomes a point tied there), a point and a curve or sketch axis (x / y: the sketch's own axes, unless a curve has that id; an axis becomes a linked construction line on it, reported in created), or two distinct lines (they become collinear), or two circles/arcs (the second lies on the first: concentric and equal, `constraints` lists both); in a 3D sketch, two points or a point and a line or circle, at least one of them drawn 3D geometry (`<3D curve>.start`, `.end`, `.through`, `.<n>`, a 3D point's id, a drawn 3D line or arc); the other may be fixed: a picked model edge is included as 3D geometry and a picked model vertex is projected onto the sketch plane, or give a model curve already included with sketch.include_3d (`<curve>.start`, `.end`, or the straight or circular curve itself) or a 2D point, line, circle or arc of the sketch", sketch_target_doc!(), model_operand_doc!(), redundant_doc!())),
    CommandSpec::new("sketch.constraint.tangent", "Tangent", crate::checked!("sketch.constraint.tangent", c_tangent))
        .in_sketch_part()
        .at("SKETCH", "CONSTRAINTS")
        .icon("c_tangent")
        .enabled(in_sketch)
        .from_selection(super::sketch_selection::tangent)
        .contract(&TANGENT_CONTRACT)
        .output(output_schema_for::<TangentResult>)
        .params(concat!("a, b: curves or sketch axes (x / y: the sketch's own axes, unless a curve has that id; an axis becomes a linked construction line on it, reported in created), or the end point of a line or an arc: that end then lies on the other curve (or on the other end point), and its curve is tangent there, in one step (`constraints` lists both); in a 3D sketch, a drawn 3D line, arc or control-point spline (or its end) with another curve (a 2D line, circle or arc, a picked or included model edge, or a drawn 3D arc or line; a drawn 3D line and drawn 3D arc given as whole curves must meet at an end) or with a plane (`xy` / `yz` / `xz`, a construction plane's name, or `{face: [x,y,z], body?}` on a planar model face)", sketch_target_doc!(), model_operand_doc!(), redundant_doc!())),
    CommandSpec::new("sketch.constraint.equal", "Equal", crate::checked!("sketch.constraint.equal", c_equal))
        .in_sketch_part()
        .at("SKETCH", "CONSTRAINTS")
        .icon("c_equal")
        .enabled(in_sketch)
        .from_selection(super::sketch_selection::equal)
        .contract(&EQUAL_CONTRACT)
        .output(output_schema_for::<EqualResult>)
        .params(concat!("a, b: two lines (same length), two circles/arcs (same radius), two ellipses (both half-axes alike), or a 2D line and a circular arc (the line matches the length along the arc). In 3D, a drawn 3D line with any line or a drawn 3D arc with any circle or arc, 2D curves and model edges included. Or curves: [a 2D pair as above, or 3 to 200 lines, circles/arcs or ellipses, all of one kind], each made equal to the first in one step, with no check for redundancy", sketch_target_doc!(), model_operand_doc!(), redundant_doc!())),
    CommandSpec::new("sketch.constraint.parallel", "Parallel", crate::checked!("sketch.constraint.parallel", c_parallel))
        .in_sketch_part()
        .at("SKETCH", "CONSTRAINTS")
        .icon("c_parallel")
        .enabled(in_sketch)
        .from_selection(super::sketch_selection::parallel)
        .contract(&PARALLEL_CONTRACT)
        .output(output_schema_for::<ConstraintResult>)
        .params(concat!("a, b: lines or sketch axes (x / y: the sketch's own axes, unless a curve has that id; an axis becomes a linked construction line on it, reported in created); in a 3D sketch, two lines at least one a drawn 3D line (the other may be an included straight model edge or a 2D line), or a drawn 3D line and a plane: xy / yz / xz, a construction plane's name, or {face: [x,y,z], body?} on a planar model face", sketch_target_doc!(), model_operand_doc!(), redundant_doc!())),
    CommandSpec::new("sketch.constraint.perpendicular", "Perpendicular", crate::checked!("sketch.constraint.perpendicular", c_perpendicular))
        .in_sketch_part()
        .at("SKETCH", "CONSTRAINTS")
        .icon("c_perpendicular")
        .enabled(in_sketch)
        .from_selection(super::sketch_selection::perpendicular)
        .contract(&PERPENDICULAR_CONTRACT)
        .output(output_schema_for::<ConstraintResult>)
        .params(concat!("a, b: lines or sketch axes (x / y: the sketch's own axes, unless a curve has that id; an axis becomes a linked construction line on it, reported in created); in a 3D sketch, two lines at least one a drawn 3D line (the other may be an included straight model edge or a 2D line), or a drawn 3D line and a plane: xy / yz / xz, a construction plane's name, or {face: [x,y,z], body?} on a planar model face", sketch_target_doc!(), model_operand_doc!(), redundant_doc!())),
    CommandSpec::new("sketch.constraint.fix", "Fix/Unfix", crate::checked!("sketch.constraint.fix", c_fix))
        .in_sketch_part()
        .at("SKETCH", "CONSTRAINTS")
        .icon("c_fix")
        .enabled(in_sketch)
        .from_selection(super::sketch_selection::fix)
        .contract(&FIX_CONTRACT)
        .output(output_schema_for::<FixResult>)
        .params(concat!("entity: point or curve | entities: [points and curves] (3D points and drawn 3D curves too, not mixed with planar ones); fixed?: bool (default: fix them all unless all are fixed, then unfix); unfixing a point placed by parameter expressions (`sketch.inspect` shows them as its `fixed_by`) frees it where they come to now, as plain numbers", sketch_target_doc!())),
    CommandSpec::new("sketch.constraint.midpoint", "MidPoint", crate::checked!("sketch.constraint.midpoint", c_midpoint))
        .in_sketch_part()
        .at("SKETCH", "CONSTRAINTS")
        .icon("c_midpoint")
        .enabled(in_sketch)
        .from_selection(super::sketch_selection::midpoint)
        .contract(&MIDPOINT_CONTRACT)
        .output(output_schema_for::<ConstraintResult>)
        .params(concat!("point, line | a, b in pick order: a point and a line or an arc (either way round; on an arc the point sits halfway along it, not at the middle of its chord), or two lines whose midpoints meet (the first stays, the second moves)", sketch_target_doc!(), model_operand_doc!(), redundant_doc!())),
    CommandSpec::new("sketch.constraint.concentric", "Concentric", crate::checked!("sketch.constraint.concentric", c_concentric))
        .in_sketch_part()
        .at("SKETCH", "CONSTRAINTS")
        .icon("c_concentric")
        .enabled(in_sketch)
        .from_selection(super::sketch_selection::concentric)
        .contract(&CONCENTRIC_CONTRACT)
        .output(output_schema_for::<ConstraintResult>)
        .params(concat!("a, b: two circles/arcs, or a circle/arc and a sketch point (including origin), in either order; the point and the curve's centre become coincident", sketch_target_doc!(), model_operand_doc!(), redundant_doc!())),
    CommandSpec::new("sketch.constraint.collinear", "Collinear", crate::checked!("sketch.constraint.collinear", c_collinear))
        .in_sketch_part()
        .at("SKETCH", "CONSTRAINTS")
        .icon("c_collinear")
        .enabled(in_sketch)
        .from_selection(super::sketch_selection::collinear)
        .contract(&COLLINEAR_CONTRACT)
        .output(output_schema_for::<ConstraintResult>)
        .params(concat!("a, b: lines or sketch axes (x / y: the sketch's own axes, unless a curve has that id; an axis becomes a linked construction line on it, reported in created); in a 3D sketch, two lines at least one a drawn 3D line (the other may be an included straight model edge or a 2D line)", sketch_target_doc!(), model_operand_doc!(), redundant_doc!())),
    CommandSpec::new("sketch.constraint.symmetry", "Symmetry", crate::checked!("sketch.constraint.symmetry", c_symmetry))
        .in_sketch_part()
        .at("SKETCH", "CONSTRAINTS")
        .icon("c_symmetry")
        .enabled(in_sketch)
        .from_selection(super::sketch_selection::symmetry)
        .contract(&SYMMETRY_CONTRACT)
        .output(output_schema_for::<SymmetryResult>)
        .params(concat!("a, b: two points or two curves (circles/arcs mirror their centres); mode?: endpoints mirrors line ends, lines mirrors two supporting lines about an axis and leaves their ends free to slide (left out: endpoints, or lines for two lines whose ends cannot mirror, such as lines with different dimensioned lengths); line: symmetry line id, or x / y for the sketch's own axes (a curve with that id wins; an axis becomes a linked construction line on it, reported in created), or for 3D points, lines, arcs and splines a plane: xy / yz / xz, a construction plane's name, or {face: [x,y,z], body?} on a planar model face; or point (or a point id as line, \"origin\" too): symmetric about that point, each pair joined by a construction line it is the midpoint of", sketch_target_doc!(), model_operand_doc!())),
    CommandSpec::new("sketch.constraint.horizontal", "Horizontal", crate::checked!("sketch.constraint.horizontal", c_horizontal))
        .in_sketch_part()
        .at("SKETCH", "CONSTRAINTS")
        .icon("c_horizontal")
        .enabled(in_sketch)
        .from_selection(super::sketch_selection::horizontal)
        .contract(&AXIS_ALIGN_CONTRACT)
        .output(output_schema_for::<AxisAlignResult>)
        .params(concat!("line: id | points: [refs] (2 to 200 distinct point ids or {midpoint: line_id}, as for sketch.constraint.horizontal_vertical); makes the line horizontal, or all points level, whichever way the line or points run now; for more than two points, redundant and determined_by in the reply describe only the first pair", sketch_target_doc!(), redundant_doc!())),
    CommandSpec::new("sketch.constraint.vertical", "Vertical", crate::checked!("sketch.constraint.vertical", c_vertical))
        .in_sketch_part()
        .at("SKETCH", "CONSTRAINTS")
        .icon("c_vertical")
        .enabled(in_sketch)
        .from_selection(super::sketch_selection::vertical)
        .contract(&AXIS_ALIGN_CONTRACT)
        .output(output_schema_for::<AxisAlignResult>)
        .params(concat!("line: id | points: [refs] (2 to 200 distinct point ids or {midpoint: line_id}, as for sketch.constraint.horizontal_vertical); makes the line vertical, or all points share one x coordinate, whichever way the line or points run now; for more than two points, redundant and determined_by in the reply describe only the first pair", sketch_target_doc!(), redundant_doc!())),
    CommandSpec::new("sketch.construction", "Normal/Construction", crate::checked!("sketch.construction", construction))
        .in_sketch_part()
        .at("SKETCH", "CREATE")
        .icon("construction")
        .key("X")
        .enabled(in_sketch)
        .contract(&CONSTRUCTION_CONTRACT)
        .output(output_schema_for::<ConstructionResult>)
        .params(concat!("curves?: [ids], points?: [point ids], at least one of them (a construction point is left out of a Hole made from the whole sketch; the origin never changes); value?: bool (default: construction unless all of them already are; a control polygon segment stays construction). A centerline made construction stops being one, and a line made normal becomes finite → changed: how many curves and points changed, construction: whether they are construction now", sketch_target_doc!())),
    CommandSpec::new("sketch.delete", "Delete Sketch Entities", crate::checked!("sketch.delete", sketch_delete)).in_sketch_part().icon("delete")
        .enabled(in_sketch)
        .contract(&DELETE_CONTRACT)
        .output(output_schema_for::<DeleteResult>)
        .params(concat!("entities: [curve, point, constraint, group, sketch pattern, 3D curve or link ids] (a pattern's id deletes it with its copies, and its sources stay; a link's id deletes its curves and points; a group's id or its axis line ungroups the group; its last member takes the group and its axis with it; every member of the group open for Edit Group Contents closes it first, so the curves drawn in it go too); preserve_projection_link?: bool (default false: break what remains of a partially deleted projection or text into normal geometry; but true when the delete takes the last piece cut from a projected edge: that edge's hidden source goes too, and the link stays for its other edges). With true, leave deleted source edges out and keep the rest linked where identifiable; otherwise break it off (listed in `broken_links` with why). Deleting part of a sketch pattern releases it: the copies left stay as ordinary geometry (listed in `released_patterns`)", sketch_target_doc!())),
    CommandSpec::new("sketch.detach_point", "Detach Sketch Point", crate::checked!("sketch.detach_point", detach_point))
        .icon("c_coincident")
        .enabled(in_sketch)
        .contract(&DETACH_POINT_CONTRACT)
        .output(output_schema_for::<DetachPointResult>)
        .params(concat!("curve: curve id, point: point ref, offset?: [dx, dy], distance?: mm along real curve, constraint?: id", sketch_target_doc!())),
    CommandSpec::new("sketch.unlink_curve_group", "Unlink Curve From Constraint Group", crate::checked!("sketch.unlink_curve_group", unlink_curve_group))
        .icon("c_equal")
        .enabled(in_sketch)
        .contract(&UNLINK_CURVE_GROUP_CONTRACT)
        .output(output_schema_for::<UnlinkCurveGroupResult>)
        .params(concat!("curve: curve id, kind: equal | parallel", sketch_target_doc!())),
    CommandSpec::new("sketch.move_point", "Drag Sketch Point", crate::checked!("sketch.move_point", move_point))
        .in_sketch_part()
        .icon("sketch_move")
        .enabled(in_sketch)
        .contract(&MOVE_POINT_CONTRACT)
        .output(output_schema_for::<MovePointResult>)
        .params(concat!("point: ref, to: [x,y]", sketch_target_doc!())),
    CommandSpec::new("sketch.move_points", "Move Sketch Points", crate::checked!("sketch.move_points", move_points))
        .icon("sketch_move")
        .enabled(in_sketch)
        .contract(&MOVE_POINTS_CONTRACT)
        .output(output_schema_for::<MovePointsResult>)
        .params(concat!(
        "moves: [{point: ref | near: [x,y], to: [x,y]}] (each point to its own target; `near`: the sketch point closest to it, \
         refused when none lies within `tolerance` or two are as close), tolerance?: mm (default 0.1)",
        sketch_target_doc!(),
        ". Returns moved: [{point, to, at, reached}] (`at`: where it ended up after the one solve; `reached`: whether that is `to`); a point placed by parameter expressions is refused, naming them (unfix it with sketch.constraint.fix first)",
    )),
    CommandSpec::new("sketch.drag", "Drag Sketch Geometry", crate::checked!("sketch.drag", drag))
        .in_sketch_part()
        .icon("sketch_move")
        .enabled(in_sketch)
        .live(drag_live)
        .contract(&DRAG_CONTRACT)
        .output(output_schema_for::<DragResult>)
        .params(concat!(
        "entity: point or curve, from: [x,y] where it was grabbed, to: [x,y], live?: bool: points and the material point grabbed on a line move toward `to` within the design constraints. When exact placement is impossible, bounded feasible steps minimize cursor distance. Splines slide by to - from; a circle or arc grabbed on its edge takes the radius to `to`, or, when the constraints hold its radius, moves by to - from as a drag of its centre does. `with?`: [point or curve ids] moves the rest of a selection with the entity as one translation (circles keep their radii). Long moves retain the solution branch; arcs cannot sweep through their starts. Returns `reached`: progress projected onto the requested move (0..1), `at`: the grabbed position for the next frame, and `retry`: budget-limited progress can continue in another frame. `live: true` shares a work budget across held-solve decomposition and cursor correction; ordinary recovery and the final model evaluation retain their existing limits, not a wall-clock deadline. Later features stay stale until `sketch.drag_end`; `dof` stays from before the drag",
        sketch_target_doc!(),
    )),
    CommandSpec::new("sketch.drag_end", "End Sketch Drag", crate::checked!("sketch.drag_end", drag_end))
        .icon("sketch_move")
        .enabled(in_sketch)
        .doc_only()
        .contract(&DRAG_END_CONTRACT)
        .output(output_schema_for::<DragEndResult>)
        .params(concat!(
        "constraint?: {command: a sketch.constraint.* id, params}: ends a drag made of `sketch.drag` `live: true` frames: adds the constraint it let go on (not kept if it over-constrains the sketch), then evaluates the whole model once; returns the constraint's result and the sketch's solved state and degrees of freedom",
        sketch_target_doc!(),
    )),
    CommandSpec::new("sketch.dimension_text", "Move Dimension Text", crate::checked!("sketch.dimension_text", dimension_text)).in_sketch_part().icon("edit")
        .enabled(in_sketch)
        .contract(&DIMENSION_TEXT_CONTRACT)
        .output(output_schema_for::<DimensionTextResult>)
        .params(concat!("dimension: constraint id or parameter name; at: [x,y] text centre (sketch coordinates) | reset: true (default place)", sketch_target_doc!())),
    CommandSpec::new("sketch.dimension_tolerance", "Dimension Tolerance", crate::checked!("sketch.dimension_tolerance", dimension_tolerance))
        .in_sketch_part()
        .icon("edit")
        .doc_only()
        .contract(&DIMENSION_TOLERANCE_CONTRACT)
        .output(output_schema_for::<DimensionToleranceResult>)
        .params("sketch?: id|name (default active); dimension: constraint id or parameter name; tolerance?: {plus, minus} | {upper, lower} (design units, degrees for an angle) | {fit: \"H7\"} | null (none); role?: normal|auxiliary|exact; count?: 2..10000 | null → the tolerance as saved (mm or radians), role, count, changed. Sets a dimension's tolerance without typing its value again (RFC 0025). One undo step"),
    CommandSpec::new("sketch.options", "Sketch Palette Options", crate::checked!("sketch.options", sketch_options))
        .in_sketch_part()
        .icon("sketch")
        .contract(&OPTIONS_CONTRACT)
        .output(output_schema_for::<OptionsResult>)
        .params(
        "sketch?: id|name (default active); any of show_profile, show_points, show_dimensions, show_constraints, show_projected, show_construction, show_control_polygons, grid, snap, slice, sketch_3d: bool. Returns them all",
    ),
    CommandSpec::new("sketch.set_color", "Sketch Color", crate::checked!("sketch.set_color", set_color))
        .icon("sketch")
        .doc_only()
        .contract(&SET_COLOR_CONTRACT)
        .output(output_schema_for::<SetColorResult>)
        .params(
        "sketch?: id|name (default active); color?: \"#rrggbb\" or [r, g, b] (0-255), left out or null to take the colour away. \
         Outside editing the sketch's finished curves take the colour and its icon is drawn in it; projected, lost, construction, \
         centreline and locked curves keep the theme's colours. Nothing is evaluated again",
    ),
    CommandSpec::new("sketch.chain", "Chain", crate::checked!("sketch.chain", chain_cmd)).in_sketch_part().icon("chain")
        .enabled(in_sketch)
        .noundo().read_only()
        .contract(&CHAIN_CONTRACT)
        .output(output_schema_for::<ChainResult>)
        .params(concat!("curve: id: the curves joined to it end to end (what a double-click selects)", sketch_target_doc!())),
    CommandSpec::new("sketch.solve", "Solve Sketch", crate::checked!("sketch.solve", solve_cmd)).in_sketch_part().icon("compute")
        .enabled(in_sketch)
        .noundo().read_only()
        .contract(&SOLVE_CONTRACT)
        .output(output_schema_for::<SolveResult>)
        .params(concat!("reports a sketch's solve as last evaluated: it does not solve again, and a sketch not yet evaluated is refused (a sheet sketch is solved now) → status (solved|failed), dof, planar_dof, failing: the constraints still violated, wires_solve: the 3D constraints' solve (null without drawn 3D curves), profiles: how many", sketch_target_doc!())),
];

// ---------------------------------------------------------------------------------------------
// Helpers

/// Edit a sketch: clone it, apply `f`, solve with the document's dimension values and store
/// it. With `strict`, an edit that makes the constraints unsolvable is rejected.
pub fn edit<T>(
    s: &mut Session,
    p: &Value,
    cmd: &str,
    strict: bool,
    f: impl FnOnce(&mut Sketch, &mut solidcraft_doc::Document) -> Result<T>,
) -> Result<(T, Value)> {
    let (out, info) = edit_solve(s, p, cmd, strict, f)?;
    Ok((out, info.and_then(|info| serde_json::to_value(info).ok()).unwrap_or(Value::Null)))
}

/// [`edit`] with a last check of the sketch it is about to store, as the edit's own solve left it
/// (`check` gets what `f` returned and that sketch): for a command that promises something about
/// the stored geometry, which a solve inside `f` cannot vouch for. Nothing changes on a refusal.
/// For a sketch of the design: its commands are not offered on a drawing sheet's sketch.
pub(super) fn edit_checked<T>(
    s: &mut Session,
    p: &Value,
    cmd: &str,
    strict: bool,
    f: impl FnOnce(&mut Sketch, &mut solidcraft_doc::Document) -> Result<T>,
    check: impl FnOnce(&T, &Sketch) -> Result<()>,
) -> Result<(T, Value)> {
    let id = sketch_store::target(s, p, cmd)?;
    let read = |out: T, sk: &Sketch| check(&out, sk).map(|()| out);
    let (out, rep) = edit_solved_reading(s, id, strict, Analysis::Freedom, |sk, doc| Ok((f(sk, doc)?, Left::Unsolved)), read)?;
    Ok((out, rep.as_ref().map(solve_info).and_then(|info| serde_json::to_value(info).ok()).unwrap_or(Value::Null)))
}

/// [`edit`] with the solve as its typed value (`None`: the edit did not solve the sketch again).
pub(super) fn edit_solve<T>(
    s: &mut Session,
    p: &Value,
    cmd: &str,
    strict: bool,
    f: impl FnOnce(&mut Sketch, &mut solidcraft_doc::Document) -> Result<T>,
) -> Result<(T, Option<SketchSolve>)> {
    if s.sheet_sketching() {
        return sketch_store::edit_sheet(s, p, cmd, f);
    }
    let id = sketch_store::target(s, p, cmd)?;
    let (out, rep) = edit_solved(s, id, strict, Analysis::Freedom, |sk, doc| Ok((f(sk, doc)?, Left::Unsolved)))?;
    Ok((out, rep.as_ref().map(solve_info)))
}

/// A solve's outcome as commands return it: `dof` counts the 3D curves' freedoms too, and a
/// sketch with drawn 3D curves also gives the planar sketch's alone (`planar_dof`, #10608).
/// `dof` leaves out infinite lines' points sliding along them (#28843); `planar_dof` keeps them,
/// so a sketch with such a point gives it too, and a constraint that ties the point still
/// removes a freedom there.
/// `solved` is the planar sketch's; a sketch with drawn 3D curves also gives `wires_solved`.
pub(super) fn solve_info(rep: &SolveReport) -> SketchSolve {
    SketchSolve {
        solved: rep.keeps_orientation(),
        dof: rep.shown_dof(),
        planar_dof: (rep.wires.is_some() || rep.sliding > 0).then_some(rep.dof),
        wires_solved: rep.wires.is_some().then(|| rep.wires_ok()),
    }
}

/// A solve's outcome as commands return it, as JSON.
pub(super) fn report_json(rep: &SolveReport) -> Value {
    serde_json::to_value(solve_info(rep)).unwrap_or(Value::Null)
}

/// What an [`edit_solved`] step leaves for the edit's own solve.
pub(super) enum Left {
    /// The sketch, solved from where it is.
    Unsolved,
    /// The sketch, solved keeping the orientation of this geometry (the last solved one, before
    /// a drag left a step placed but unsolved), which is put back if that solve fails.
    MovedFrom(drag::Geometry),
    /// The sketch, solved with the dimensions' values (from the parameters) applied.
    Solved,
}

impl Left {
    /// Solved again by the edit even when already solved (for its report).
    pub(super) fn solve_again(self) -> Left {
        match self {
            Left::Solved => Left::Unsolved,
            left => left,
        }
    }
}

/// `edit` of sketch `id` for a step that may solve the sketch itself: when it returns
/// [`Left::Solved`] (and offsets need not be recomputed) the sketch is not solved again and the
/// report is `None`.
/// `analysis` must be `Full` when the report is published without a model evaluation (a live
/// drag); command JSON only consumes freedom, and its later model evaluation publishes a full report.
pub(super) fn edit_solved<T>(
    s: &mut Session,
    id: u64,
    strict: bool,
    analysis: Analysis,
    f: impl FnOnce(&mut Sketch, &mut solidcraft_doc::Document) -> Result<(T, Left)>,
) -> Result<(T, Option<SolveReport>)> {
    edit_solved_reading(s, id, strict, analysis, f, |out, _| Ok(out))
}

/// [`edit_solved`], with `read` making the reply from what `f` returned and the solved sketch: the
/// place for whatever holds a point by its index, since points a rebuilt offset left go after it.
/// Nothing is stored when it refuses ([`edit_checked`]).
fn edit_solved_reading<T, U>(
    s: &mut Session,
    id: u64,
    strict: bool,
    analysis: Analysis,
    f: impl FnOnce(&mut Sketch, &mut solidcraft_doc::Document) -> Result<(T, Left)>,
    read: impl FnOnce(T, &Sketch) -> Result<U>,
) -> Result<(U, Option<SolveReport>)> {
    #[cfg(test)]
    design_copies::record();
    let mut doc = (*s.doc).clone();
    // The next frame of a live gesture on this sketch, nothing else run since the last one: its
    // links are as that frame projected them, from a model that hasn't changed (#3222).
    let fresh = s
        .live_links
        .as_ref()
        .is_some_and(|(sketch, after, revision)| *sketch == id && std::sync::Arc::ptr_eq(after, &s.doc) && *revision == s.revision);
    let (mut sk, steps) = EditSteps::start(s, &doc, id, strict, fresh)?;
    let (out, left) = f(&mut sk, &mut doc)?;
    if !sk.diametral_tapers.is_empty() {
        let ids: std::collections::HashSet<_> = sk.constraints.iter().filter(|c| !c.driven).map(|c| c.id.as_str()).collect();
        sk.diametral_tapers.retain(|id| ids.contains(id.as_str()));
    }
    let mut rep = steps.finish(&doc, &mut sk, left, analysis)?;
    let out = read(out, &sk)?;
    let gone = sk.drop_offset_leftovers();
    if let Some(rep) = rep.as_mut() {
        rep.forget_points(&gone);
    }
    sketch_store::write(&mut doc, id, sk)?;
    s.set_doc(doc);
    Ok((out, rep))
}

/// What [`edit`] (not strict) of a design sketch would reply, without copying the design or
/// keeping the edit (#27954): the [`EditSteps`] [`edit_solved`] runs for it on a scratch session,
/// on a copy of the sketch alone, stopping before the edit is written to the design. `f` reads
/// the design and must not need to change it. A scratch session has no live links, so the links
/// are always refreshed here.
/// `Ok(None)` from `f` stops before the solve, for the caller to run the edit for real elsewhere.
pub(super) fn preview_edit<T>(
    s: &Session,
    p: &Value,
    cmd: &str,
    f: impl FnOnce(&mut Sketch, &solidcraft_doc::Document) -> Result<Option<T>>,
) -> Result<Option<(T, Value)>> {
    let doc = &*s.doc;
    let id = sketch_store::target(s, p, cmd)?;
    let (mut sk, steps) = EditSteps::start(s, doc, id, false, false)?;
    let Some(out) = f(&mut sk, doc)? else { return Ok(None) };
    let rep = steps.finish(doc, &mut sk, Left::Unsolved, Analysis::Freedom)?;
    Ok(Some((out, rep.as_ref().map_or(Value::Null, report_json))))
}

/// The steps of an edit of design sketch `id` around the change itself, shared by
/// [`edit_solved`] and [`preview_edit`] so a preview runs the same code as the edit (#27954):
/// [`EditSteps::start`] gives the sketch the change starts from, and [`EditSteps::finish`]
/// solves and checks the changed sketch, up to writing it to the design.
struct EditSteps {
    id: u64,
    live_driven: Option<std::collections::BTreeMap<String, solidcraft_doc::expr::Value>>,
    stored: solidcraft_sketch::DrivingValues,
    pre: Vec<String>,
    before: Option<Unedited>,
    guard: Option<super::sketch_group::GroupGuard>,
}

/// What a strict edit compares the changed sketch with, to tell what it changed (see [`Strict`]).
struct Unedited {
    points: solidcraft_sketch::SharedVec<solidcraft_sketch::SPoint>,
    curves: solidcraft_sketch::SharedVec<solidcraft_sketch::Curve>,
    constraints: Vec<solidcraft_sketch::Constraint>,
    groups: Vec<solidcraft_sketch::SketchGroup>,
    wires: Vec<solidcraft_sketch::Wire>,
    wire_constraints: Vec<solidcraft_sketch::WireConstraint>,
    held: std::collections::HashSet<String>,
    was_big: bool,
}

impl EditSteps {
    /// Sketch `id` of `doc` as an edit starts from it: its pattern values applied and, unless
    /// `links_fresh`, its links refreshed.
    fn start(s: &Session, doc: &solidcraft_doc::Document, id: u64, strict: bool, links_fresh: bool) -> Result<(Sketch, EditSteps)> {
        let live_driven = (!s.model.results.is_empty()).then(|| s.model.state().driven_params());
        let mut sk = sketch_store::read(doc, id)?.clone();
        if sk.patterns.iter().any(solidcraft_sketch::SketchPattern::has_expressions) {
            doc.apply_pattern_values(&doc.param_values_with(live_driven.as_ref()).0, &mut sk)?;
        }
        if !links_fresh {
            super::sketch_project::refresh(s, doc, id, &mut sk);
        }
        if strict && let Some(shown) = shown_if_shrunk(s, doc, id, live_driven.as_ref(), &sk) {
            sk = shown;
        }
        // A sketch from before offsets came to rest (#6611) would creep on with this edit.
        sk.free_restless_offset_ends();
        // The stored sketch is solved for its stored values.
        let stored = sk.driving_values();
        // The constraints the sketch has before the edit: a conflict message must not name one the
        // edit itself adds (the trial already holds it under the id it would get, #9735).
        let pre: Vec<String> = sk.constraints.iter().map(|c| c.id.clone()).chain(sk.wire_constraints.iter().map(|c| c.id.clone())).collect();
        // What the edit changes: a strict edit is refused for breaking the planar sketch only when
        // it changed the planar sketch, and for breaking 3D constraints only when it changed the 3D
        // curves or their constraints, and only constraints that held before it or that it adds
        // (#10608). A 3D sketch too large to solve refuses only an edit that makes it so.
        let before = strict.then(|| Unedited {
            points: sk.points.clone(),
            curves: sk.curves.clone(),
            constraints: sk.constraints.clone(),
            groups: sk.groups.clone(),
            wires: sk.wires.clone(),
            wire_constraints: sk.wire_constraints.clone(),
            held: sk.wire_constraints_holding(),
            was_big: s.model.state().sketch(id).and_then(|k| k.report.wires.as_ref()).is_some_and(|w| w.oversized.is_some() || w.out_of_time),
        });
        // A closed group keeps its shape, and an open one keeps everything outside it still.
        let guard = super::sketch_group::GroupGuard::new(&sk);
        Ok((sk, EditSteps { id, live_driven, stored, pre, before, guard }))
    }

    /// The changed sketch `sk` solved as `left` asks, settled, and checked as the design would
    /// keep it. When it returns [`Left::Solved`] (and offsets need not be recomputed) the sketch
    /// is not solved again and the report is `None`.
    fn finish(self, doc: &solidcraft_doc::Document, sk: &mut Sketch, left: Left, analysis: Analysis) -> Result<Option<SolveReport>> {
        let EditSteps { id, live_driven, stored, pre, before, guard } = self;
        if let Some(guard) = &guard {
            guard.check(sk, "")?;
        }
        // A group the edit left without members goes with its axis (positions kept by index for a
        // drag's reference stay as they are).
        if !matches!(left, Left::MovedFrom(_)) {
            sk.prune_groups_and_axes();
        }
        let strictness = match before {
            Some(Unedited { points, curves, constraints, groups, wires, wire_constraints, held, was_big }) => Strict {
                planar: sk.points != points || sk.curves != curves || sk.constraints != constraints || sk.groups != groups,
                wires: sk.wires != wires || sk.wire_constraints != wire_constraints,
                held,
                was_big,
            },
            None => Strict::default(),
        };
        // A curve that took an offset spline's generated node (drawn from its end) gets its own point there.
        sk.detach_offset_points()?;
        let offsets = !sk.offsets.is_empty() || sk.has_freeform_offsets();
        let mut rep = match left {
            // A drag step solved it (held, with the dimensions' values applied).
            Left::Solved if !offsets => None,
            // A drag left a step placed but unsolved: solve it keeping the orientation of the last
            // solved positions. A drag changes no values, so there is nothing to continue.
            Left::MovedFrom(last) => {
                doc.apply_dimension_values(&doc.param_values_with(live_driven.as_ref()).0, sk)?;
                sk.refresh_offsets()?;
                let solve = |sk: &mut Sketch| -> Result<SolveReport> {
                    let first_analysis = if offsets { Analysis::StatusOnly } else { analysis };
                    let readings = DrivenReadings::of(sk);
                    let mut rep = counted_solve(sk, &Hold::default(), Some(&last.pos), first_analysis, None);
                    if offsets {
                        // Only the last of the two solves is kept, and what the driven angles read there.
                        readings.restore_angles(sk);
                        sk.refresh_offsets()?;
                        rep = counted_solve(sk, &Hold::default(), Some(&last.pos), analysis, None);
                    }
                    // The 3D curves' report too, so every reply counts their freedoms alike.
                    if sk.wires.iter().any(|w| w.link.is_none() && !w.fit.is_empty()) {
                        rep.wires = Some(sk.solve_wires_with(None, analysis != Analysis::StatusOnly));
                    }
                    Ok(rep)
                };
                // Whether `settle` keeps what the solve made of `before`.
                let keeps =
                    |rep: &SolveReport, before: &Sketch, sk: &Sketch| rep.keeps_orientation() && !flung(before, sk) && shrunk(before, sk).is_none();
                let mut unsolved = sk.clone();
                let mut rep = solve(sk)?;
                // `settle` would store the placed step as it is. The last solved state, solved, goes
                // back instead; a sketch that already failed before the drag doesn't solve from it
                // either, and keeps the step.
                if !keeps(&rep, &unsolved, sk) {
                    let mut back = unsolved.clone();
                    last.restore(&mut back);
                    back.refresh_offsets()?;
                    let before = back.clone();
                    let again = solve(&mut back)?;
                    if keeps(&again, &before, &back) {
                        (*sk, unsolved, rep) = (back, before, again);
                    }
                }
                Some(settle(strictness, rep, sk, unsolved, &pre)?)
            }
            // Solved for the document's values, continuing from the stored solved state.
            Left::Solved | Left::Unsolved => {
                let (vals, _) = doc.param_values_with(live_driven.as_ref());
                let placed = offsets.then(|| sk.clone());
                sk.refresh_offsets()?;
                let mut unsolved = sk.clone();
                #[cfg(test)]
                solve_counts::record(analysis);
                let mut rep = doc.solve_sketch_with_analysis(&vals, sk, &stored, None, analysis)?;
                // An offset's end and its source's end that would push each other on for ever: the
                // offset's ends slide instead (#6611), from where the edit left them, when the
                // sketch solves that way.
                let freed = placed.filter(|_| rep.keeps_orientation()).and_then(|mut placed| {
                    let mut solved = sk.clone();
                    solved.free_restless_offset_ends().then(|| {
                        placed.offsets = solved.offsets;
                        placed
                    })
                });
                if let Some(mut slid) = freed {
                    slid.refresh_offsets()?;
                    let before = slid.clone();
                    let again = doc.solve_sketch_with_analysis(&vals, &mut slid, &stored, None, analysis)?;
                    if again.keeps_orientation() {
                        (*sk, unsolved, rep) = (slid, before, again);
                    }
                }
                Some(settle(strictness, rep, sk, unsolved, &pre)?)
            }
        };
        if let Some(r) = rep.as_mut() {
            doc.discount_traces(id, sk, r);
        }
        // What `sketch_store::write` checks too.
        sketch_store::checked(sk)?;
        Ok(rep)
    }
}

/// The stored sketch `sk` solved, when solving it as it is shrinks a curve to a point: `None`
/// when it shrinks none, does not solve or throws points far away. An edit that isn't strict
/// stores such a sketch as it was before the solve ([`settle`]), so the curve has a stored length
/// and shows with none. A strict edit starts from the sketch as it shows, as a sheet sketch's
/// edits do: from the stored length, each one shrank the curve again and was refused for it,
/// whatever it changed (#33391).
fn shown_if_shrunk(
    s: &Session,
    doc: &solidcraft_doc::Document,
    id: u64,
    live_driven: Option<&std::collections::BTreeMap<String, solidcraft_doc::expr::Value>>,
    sk: &Sketch,
) -> Option<Sketch> {
    // The evaluated sketch says whether a curve shrank, so any other sketch costs no solve here.
    shrunk(sk, &s.model.state().sketch(id)?.sketch)?;
    solved_now(doc, live_driven, sk).filter(|solved| shrunk(sk, solved).is_some())
}

/// The stored sketch `sk` solved for the values it has now (`live_driven`: what the evaluated
/// model's driven dimensions measure, as the edit's own solve reads them), which is the sketch as
/// it shows: the stored one is solved for the values of its last edit, and a measurement another
/// sketch takes may have changed since. `None` when that does not solve or throws points far away.
fn solved_now(
    doc: &solidcraft_doc::Document,
    live_driven: Option<&std::collections::BTreeMap<String, solidcraft_doc::expr::Value>>,
    sk: &Sketch,
) -> Option<Sketch> {
    let mut solved = sk.clone();
    solved.refresh_offsets().ok()?;
    #[cfg(test)]
    solve_counts::record(Analysis::StatusOnly);
    let values = doc.param_values_with(live_driven).0;
    let rep = doc.solve_sketch_with_analysis(&values, &mut solved, &sk.driving_values(), None, Analysis::StatusOnly).ok()?;
    // Its 3D curves are checked against the stored ones here: the edit's own check compares with
    // the sketch it starts from, so a 3D curve this solve moved too far would pass it.
    (rep.keeps_orientation() && !flung(sk, &solved) && wire_collapse(sk, &solved).is_none()).then_some(solved)
}

/// [`solved_now`] for a command that works on the geometry as it shows, inside its `edit`: `None`
/// also when the solve shrinks a curve to a point, which the edit's own solve is left to judge.
/// The 3D curves are left as they are stored: such a command changes none, and a strict edit
/// judges the ones that changed.
pub(super) fn as_shown(
    doc: &solidcraft_doc::Document,
    live_driven: Option<&std::collections::BTreeMap<String, solidcraft_doc::expr::Value>>,
    sk: &Sketch,
) -> Option<Sketch> {
    let mut solved = solved_now(doc, live_driven, sk).filter(|solved| shrunk(sk, solved).is_none())?;
    solved.wires.clone_from(&sk.wires);
    solved.wire_constraints.clone_from(&sk.wire_constraints);
    Some(solved)
}

/// An edit's solve outcome: with `strict`, a solve that fails or turns the sketch over is an
/// error; otherwise such a sketch is stored as the edit left it before the solve, its values
/// and geometry together, so the stored sketch stays solved for its stored values.
/// `pre` are the constraint ids the sketch had before the edit: the trial already holds any
/// constraint the edit adds, under the id it would get, so a conflict list that named it would
/// name an id the sketch does not have yet (#9735).
/// The 3D constraints (#10608) are settled apart, see [`Strict`]. A 3D group that fails moves
/// none of its curves; a planar solve that fails keeps the 3D curves as the 3D solve left them.
fn settle(strict: Strict, mut rep: SolveReport, sk: &mut Sketch, unsolved: Sketch, pre: &[String]) -> Result<SolveReport> {
    let Strict { planar: strict, wires: strict_wires, held, was_big } = strict;
    let collapse = wire_collapse(&unsolved, sk);
    if strict_wires && let Some(why) = collapse.clone() {
        return Err(EngineError::Other(why));
    }
    if let Some(w) = rep.wires.as_ref().filter(|w| strict_wires && !w.ok) {
        if w.oversized.is_some() || w.out_of_time {
            if !was_big {
                return Err(EngineError::Other(w.failure(|f| f.to_string())));
            }
        } else {
            // What it breaks: a constraint that held before the edit, or one the edit adds.
            let broken: Vec<&String> = w.failing.iter().filter(|id| held.contains(*id) || !pre.contains(*id)).collect();
            let had: Vec<String> = broken.iter().filter(|id| pre.contains(**id)).map(|id| (*id).clone()).collect();
            if !broken.is_empty() && had.is_empty() {
                return Err(EngineError::Other(
                    "that would over-constrain the 3D sketch (it conflicts with what its other 3D constraints already determine)".into(),
                ));
            }
            if !had.is_empty() {
                return Err(EngineError::Other(format!("that would over-constrain the 3D sketch (conflicts with {})", had.join(", "))));
            }
        }
    }
    // A non-strict edit's 3D solve that squeezed a curve away keeps the curves as the edit left them.
    if !strict_wires && collapse.is_some() {
        sk.wires.clone_from(&unsolved.wires);
    }
    if strict && !rep.keeps_orientation() {
        let mut held = String::new();
        if rep.folded.is_empty() && rep.oversized.is_none() && !rep.failing.is_empty() {
            // The solve names the constraints it gave up on, which may leave out ones the conflict
            // needs and take in ones it does not: the edit's own new constraints, probed against
            // the sketch's, name the set they conflict with, as a constraint command does.
            let new: Vec<String> = sk.constraints.iter().filter(|c| !pre.contains(&c.id)).map(|c| c.id.clone()).collect();
            let probed = if new.is_empty() { Vec::new() } else { conflict_probe(sk, &new) };
            let had: Vec<String> =
                if probed.is_empty() { rep.failing.iter().filter(|id| pre.iter().any(|p| p == *id)).cloned().collect() } else { probed };
            held = held_in_conflict(sk, &new.into_iter().chain(had.iter().cloned()).collect::<Vec<_>>());
            if had.is_empty() {
                return Err(EngineError::Other(format!(
                    "that would over-constrain the sketch (it conflicts with what the other constraints already determine){held}"
                )));
            }
            rep.failing = had;
        }
        return Err(EngineError::Other(rep.failure(|f| format!("that would over-constrain the sketch (conflicts with {f}){held}"))));
    }
    // A solve that throws points far beyond the sketch found a far solution of its constraints,
    // not the one the edit means (a line squeezed to a point under a direction constraint, an
    // angle between sides that can't take it): it counts as one that fails.
    let far = flung(&unsolved, sk);
    if strict && far {
        return Err(EngineError::Other(
            "that would throw points of the sketch far away: its constraints have no solution near the sketch as it is".into(),
        ));
    }
    // A solve that shrinks a line or circle to a point met its constraints only by squeezing
    // that curve away (a corner made the midpoint of the opposite side of its rectangle).
    let gone = shrunk(&unsolved, sk);
    if strict && let Some(curve) = &gone {
        return Err(EngineError::Other(shrink_message(sk, curve)));
    }
    if !rep.keeps_orientation() || far || gone.is_some() {
        let (wires, wire_constraints) = (std::mem::take(&mut sk.wires), std::mem::take(&mut sk.wire_constraints));
        *sk = unsolved;
        (sk.wires, sk.wire_constraints) = (wires, wire_constraints);
    }
    Ok(rep)
}

/// Which failures refuse an edit's solve: the planar sketch's when the edit changed it
/// (`planar`), the 3D constraints' when it changed the 3D curves or their constraints (`wires`)
/// and they held before it (`wires_held`). An edit is not refused for a failure it did not touch.
#[derive(Clone, Default)]
pub(super) struct Strict {
    planar: bool,
    wires: bool,
    held: std::collections::HashSet<String>,
    was_big: bool,
}

/// Why solving `before` into `after` collapsed a drawn 3D curve (#10608), as `shrunk` and
/// `flung` judge planar geometry: a line or arc from longer (or wider) than 1e-3 to shorter
/// than 1e-5, or a point thrown further than [`FLUNG`] times the 3D curves' size.
pub(super) fn wire_collapse(before: &Sketch, after: &Sketch) -> Option<String> {
    let size = |w: &solidcraft_sketch::Wire| match (w.arc, w.fit.as_slice()) {
        (Some(a), _) => Some(a.radius),
        (None, [p, q]) => Some(p.dist(*q)),
        _ => None,
    };
    let drawn = |sk: &Sketch| {
        sk.wires
            .iter()
            .filter(|w| w.link.is_none() && !w.fit.is_empty())
            .map(|w| (w.id.clone(), w.clone()))
            .collect::<std::collections::HashMap<_, _>>()
    };
    let (old, new) = (drawn(before), drawn(after));
    for w in after.wires.iter().filter(|w| w.link.is_none() && !w.fit.is_empty()) {
        let id = &w.id;
        if let Some(o) = old.get(id)
            && matches!((size(o), size(w)), (Some(b), Some(a)) if b > 1e-3 && a < 1e-5)
        {
            return Some(format!("that would shrink {id} to a point: its 3D constraints can only be met without it"));
        }
    }
    let (lo, hi) = old.values().flat_map(|w| w.fit.iter().copied()).fold(
        (
            cad_values::Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY),
            cad_values::Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
        ),
        |(lo, hi), p| (lo.min(p), hi.max(p)),
    );
    let span = if lo.x <= hi.x { lo.dist(hi) } else { 0.0 };
    // A 3D dimension may ask for more than the curves span now (its largest driving value).
    let longest =
        after.wire_constraints.iter().filter(|c| !c.driven && !c.kind.is_angle()).filter_map(|c| c.kind.value()).map(f64::abs).fold(0.0, f64::max);
    let reach = FLUNG * (span + longest).max(1.0);
    let thrown = new.iter().any(|(id, w)| old.get(id).is_some_and(|o| o.fit.iter().zip(&w.fit).any(|(p, q)| !(p.dist(*q) <= reach))));
    thrown.then(|| "that would throw 3D points of the sketch far away: its 3D constraints have no solution near the sketch as it is".to_string())
}

fn shrank_to_point(before: f64, after: f64) -> bool {
    before > 1e-3 && after < 1e-5
}

/// The first line or circle that solving `before` into `after` shrank to a point: longer (or
/// wider) than 1e-3 before and shorter than 1e-5 after. A length a dimension asks for is never
/// that short. 1e-6 let a side squeezed to 1.2e-6 by one solve through, and the next solve
/// took it the rest of the way. An arc is judged twice, by its radius and by its length, each
/// against its own size before: an arc whose sweep closes up has both ends on one point, whatever
/// its radius, and an arc that was a hair long still loses its radius to nothing. A line a
/// little longer than 1e-5 after counts as well when the solve lost its direction
/// ([`off_its_axis`]).
fn shrunk(before: &Sketch, after: &Sketch) -> Option<String> {
    let sizes = |sk: &Sketch, i: usize| -> [Option<f64>; 2] {
        match sk.curves.get(i).map(|c| &c.kind) {
            Some(CurveKind::Line { .. }) => [line_pts(sk, i).map(|(a, b)| a.dist(b)), None],
            Some(CurveKind::Arc { .. }) => [sk.radius(i), arc_len(sk, i)],
            Some(CurveKind::Circle { .. }) => [sk.radius(i), None],
            _ => [sk.lead_in_round(i).map(|(_, r)| r), None],
        }
    };
    (0..before.curves.len().min(after.curves.len()))
        .find(|&i| {
            let (b, a) = (sizes(before, i), sizes(after, i));
            b.iter()
                .zip(&a)
                .any(|pair| matches!(pair, (Some(b), Some(a)) if shrank_to_point(*b, *a) || (*b > 1e-3 && *a < 1e-3 && off_its_axis(after, i))))
        })
        .and_then(|i| after.curves.get(i).map(|c| c.id.clone()))
}

/// Whether line `l`, shorter than 1e-3, visibly leaves the direction its Horizontal or Vertical
/// constraint asks for. The solver accepts a line's ends 1e-6 out of level, which on a line this
/// short can be any direction: squeezed that far the line only seems to hold the constraint, and
/// what is tangent to it leans over with it (#39656). A line that is meant to be this short is
/// solved to far less than the 1e-4 (its slope) allowed here.
fn off_its_axis(sk: &Sketch, l: usize) -> bool {
    let Some(along) = line_pts(sk, l).and_then(|(a, b)| cad_geom::sketch::line_direction(a, b)) else { return false };
    sk.constraints.iter().filter(|c| !c.driven).any(|c| match c.kind {
        ConstraintKind::Horizontal { l: held } => held == l && cad_geom::sketch::along(Vec2::Y, along).abs() > 1e-4,
        ConstraintKind::Vertical { l: held } => held == l && cad_geom::sketch::along(Vec2::X, along).abs() > 1e-4,
        _ => false,
    })
}

/// Why a solve that shrank `curve` to a point is refused; a group's curve or axis names the group,
/// which would collapse onto its origin.
fn shrink_message(sk: &Sketch, curve: &str) -> String {
    match sk.groups.iter().find(|b| b.axis == curve || b.curves.iter().any(|c| c == curve)) {
        Some(b) => format!("that would shrink group {} to a point: its constraints can only be met by collapsing it", b.label()),
        None => match full_round_radius(sk, curve) {
            Some(r) => format!(
                "that would shrink {curve} to a point: the arcs at its ends would make a full round (radius {} mm), which needs {curve} removed, and only the Fillet tool removes it; keep the radius below that, or make the full round with Fillet",
                super::sketch_modify::plain_millimetres(r)
            ),
            None => format!("that would shrink {curve} to a point: its constraints can only be met without it"),
        },
    }
}

/// The radius of the full round made by the arcs on both ends of line `curve`, which a solve
/// squeezed to a point in `sk` (#29573): two fillets side by side whose radius reached half the
/// width. The Fillet tool makes it by removing the line; a solve cannot remove a curve. The arcs
/// are found by the end points they share with the line, not by where they lie.
fn full_round_radius(sk: &Sketch, curve: &str) -> Option<f64> {
    let line = sk.curves.iter().find(|c| c.id == curve)?;
    let CurveKind::Line { a: start, b: end } = line.kind else { return None };
    let arc_at = |q: usize| {
        sk.curves.iter().enumerate().find_map(|(i, c)| match c.kind {
            CurveKind::Arc { a, b, .. } if a == q || b == q => Some(i),
            _ => None,
        })
    };
    let (first, second) = (arc_at(start)?, arc_at(end)?);
    if first == second {
        return None;
    }
    Some(sk.radius(first)?.max(sk.radius(second)?))
}

/// Why a value edit that turns the solved sketch `before` over is refused, when a rounded corner
/// has no room for the radius `asked` gives it (#41698): the corner and the radius it must stay
/// below. `None` when the edit changes anything but radii or moves what the sketch projects, since
/// the lines then move too.
pub(crate) fn round_too_large(doc: &solidcraft_doc::Document, before: &Sketch, asked: &Sketch) -> Option<String> {
    let was = before.driving_values();
    let only_radii = asked
        .constraints
        .iter()
        .filter(|c| !c.driven)
        .all(|c| matches!(c.kind, ConstraintKind::Radius { .. } | ConstraintKind::Diameter { .. }) || was.get(&c.id).copied() == c.kind.value());
    // Each projected point, and each projected curve with the numbers it has besides its points.
    let projected = |sk: &Sketch| -> (Vec<_>, Vec<_>) {
        let points = sk.points.iter().filter(|p| p.link.is_some()).map(|p| (p.id.clone(), p.pos.x, p.pos.y));
        let curves = sk.curves.iter().filter(|c| c.link.is_some()).map(|c| (c.id.clone(), c.kind.clone()));
        (points.collect(), curves.collect())
    };
    if !only_radii || projected(before) != projected(asked) {
        return None;
    }
    let round = before.round_without_room(asked)?;
    let shown = |v: f64| super::sketch_modify::length_shown(doc, v, || format!("{} mm", super::sketch_modify::plain_millimetres(v)));
    Some(format!(
        "the radius {} is too large for the rounded corner {}: with the lines beside it as they are, it must be smaller than {}",
        shown(round.radius),
        round.arc,
        shown(round.largest)
    ))
}

/// A solve moving some point further than this many times the sketch's size (and its largest
/// dimension value) has thrown the geometry to a far solution.
const FLUNG: f64 = 1000.0;

/// Why a solve from `before` into `after` collapses the sketch, in the words `settle` uses to
/// refuse an edit's solve: a line or circle shrunk to a point, or points thrown far away.
/// `None` when the solved shape is one the edit can mean. Value edits (`Session::settle_value_edit`)
/// run the same checks, so a parameter, a configuration row or the dimension editor cannot
/// store a sketch whose curve has been squeezed away and which can never be solved back.
pub(crate) fn collapse_reason(before: &Sketch, after: &Sketch) -> Option<String> {
    if let Some(curve) = shrunk(before, after) {
        return Some(shrink_message(after, &curve));
    }
    if flung(before, after) {
        return Some("that would throw points of the sketch far away: its constraints have no solution near the sketch as it is".into());
    }
    // The 3D curves too (#10608).
    wire_collapse(before, after)
}

/// Did solving `before` into `after` throw some point further than [`FLUNG`] times the sketch's
/// size, or to no number at all?
fn flung(before: &Sketch, after: &Sketch) -> bool {
    let (lo, hi) = before
        .points
        .iter()
        .map(|p| p.pos)
        .filter(|p| p.x.is_finite() && p.y.is_finite())
        .fold((Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY)), |(lo, hi), p| {
            (Vec2::new(lo.x.min(p.x), lo.y.min(p.y)), Vec2::new(hi.x.max(p.x), hi.y.max(p.y)))
        });
    let size = if lo.x <= hi.x { lo.dist(hi) } else { 0.0 };
    let longest = after.driving_values().values().map(|v| v.abs()).filter(|v| v.is_finite()).fold(0.0, f64::max);
    let reach = FLUNG * (size + longest).max(1.0);
    after.points.iter().zip(&before.points).any(|(a, b)| !(a.pos.dist(b.pos) <= reach))
}

/// The sketch solves of `edit` and drags, counted in tests (see [`solve_with`]).
pub(super) fn counted_solve(
    sk: &mut Sketch,
    hold: &Hold,
    reference: Option<&[Vec2]>,
    analysis: Analysis,
    budget: Option<&mut Budget>,
) -> SolveReport {
    #[cfg(test)]
    solve_counts::record(analysis);
    solve_with(sk, hold, reference, analysis, budget)
}

/// What the driven dimensions measure in the model as it is now, which the values stored with the
/// design may not be: the edit's own solve takes these, so the solves and values a command uses
/// inside its edit must too. Read before the edit begins. `None` before the design is evaluated,
/// and on a sheet, whose sketches are solved with the sheet's own values.
pub(super) fn measured_now(s: &Session) -> Option<std::collections::BTreeMap<String, solidcraft_doc::expr::Value>> {
    (!s.sheet_sketching() && !s.model.results.is_empty()).then(|| s.model.state().driven_params())
}

/// Inside an `edit` closure: solve the sketch for the document's parameter values from its
/// stored solved state, as the edit's own solve does, for commands that work on the current
/// geometry. `live_driven` is what [`measured_now`] gave before the edit began.
pub(super) fn solve_current(
    sk: &mut Sketch,
    doc: &solidcraft_doc::Document,
    live_driven: Option<&std::collections::BTreeMap<String, solidcraft_doc::expr::Value>>,
) -> Result<SolveReport> {
    let stored = sk.driving_values();
    let (values, _) = doc.param_values_with(live_driven);
    Ok(doc.solve_sketch_with_analysis(&values, sk, &stored, None, Analysis::Freedom)?)
}

/// Why a command that works on the solved sketch stops: `what`, with the constraints that do not
/// solve named, so the user knows which ones to change (#4583).
pub(super) fn unsolved(rep: &SolveReport, what: &str) -> String {
    rep.failure(|ids| if ids.is_empty() { what.to_string() } else { format!("{what} (conflicting: {ids})") })
}

/// Copies of the whole design [`edit_solved`] made on this thread (#27954), and the one an
/// insert's texts are linked into (#28869).
#[cfg(test)]
pub(super) mod design_copies {
    use std::cell::Cell;

    thread_local! {
        static COUNT: Cell<usize> = const { Cell::new(0) };
    }

    pub fn record() {
        COUNT.with(|c| c.set(c.get() + 1));
    }

    /// The count since the last call.
    pub fn take() -> usize {
        COUNT.with(|c| c.replace(0))
    }
}

/// Solves run on this thread by [`counted_solve`] and the edit's own solve: (all of them, those
/// with a rank analysis).
#[cfg(test)]
pub(super) mod solve_counts {
    use std::cell::Cell;

    use solidcraft_sketch::Analysis;

    thread_local! {
        static COUNTS: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
    }

    pub fn record(analysis: Analysis) {
        COUNTS.with(|c| {
            let (n, full) = c.get();
            c.set((n + 1, full + usize::from(analysis != Analysis::StatusOnly)));
        });
    }

    /// The counts since the last call.
    pub fn take() -> (usize, usize) {
        COUNTS.with(|c| c.replace((0, 0)))
    }
}

/// How close (mm) a new point must land to an existing one to be connected to it.
pub(super) const CONNECT_TOL: f64 = 1e-6;

fn expr_mentions_ident(expr: &str, ident: &str) -> bool {
    if ident.is_empty() {
        return false;
    }
    let is_id = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b':';
    let bytes = expr.as_bytes();
    let mut start = 0;
    while start < bytes.len() {
        while start < bytes.len() && !is_id(bytes[start]) {
            start += 1;
        }
        let mut end = start;
        while end < bytes.len() && is_id(bytes[end]) {
            end += 1;
        }
        if end > start && &expr[start..end] == ident {
            return true;
        }
        start = end;
    }
    false
}

fn point_is_protected(sk: &Sketch, idx: usize) -> bool {
    if idx == 0 {
        return true;
    }
    let Some(pt) = sk.points.get(idx) else {
        return true;
    };
    if pt.fixed || pt.link.is_some() || pt.exprs.is_some() {
        return true;
    }
    // A group keeps its points by id, each tied to its axis.
    if sk.groups.iter().any(|b| b.points.iter().any(|(id, _)| *id == pt.id))
        || sk.curves.iter().any(|c| c.kind.uses(idx) && sk.groups.iter().any(|b| b.axis == c.id || b.curves.contains(&c.id)))
    {
        return true;
    }
    if sk.text_exprs().into_iter().any(|(_, expr)| expr_mentions_ident(expr, &pt.id))
        || sk.constraints.iter().filter_map(|c| c.param.as_deref()).any(|expr| expr_mentions_ident(expr, &pt.id))
    {
        return true;
    }
    let offset_curves: std::collections::HashSet<&str> = sk
        .offsets
        .iter()
        .flat_map(|o| o.outputs.iter().map(String::as_str))
        .chain(sk.freeform_offsets.iter().map(|o| o.output.as_str()))
        .chain(sk.freeform_chain_offsets.iter().flat_map(|o| o.outputs.iter().map(String::as_str)))
        .collect();
    if sk.curves.iter().enumerate().any(|(ci, c)| c.kind.uses(idx) && (sk.is_linked_curve(ci) || offset_curves.contains(c.id.as_str()))) {
        return true;
    }
    sk.constraints.iter().any(|c| match c.kind {
        ConstraintKind::Fix { p } | ConstraintKind::Pierce { p, .. } => p == idx,
        ConstraintKind::PatternPoint { p, q, center, .. } => p == idx || q == idx || center == Some(idx),
        _ => false,
    })
}

fn can_merge_points(sk: &Sketch, survive: usize, remove: usize) -> bool {
    if survive == remove || survive >= sk.points.len() || remove >= sk.points.len() {
        return false;
    }
    if point_is_protected(sk, survive) || point_is_protected(sk, remove) {
        return false;
    }
    if sk.curves.iter().any(|c| c.kind.uses(survive) && c.kind.uses(remove)) {
        return false;
    }
    !sk.constraints.iter().any(|other| {
        let points = other.kind.indices().0;
        !matches!(other.kind, ConstraintKind::Coincident { .. }) && points.contains(&survive) && points.contains(&remove)
    })
}

pub(super) fn merge_points(sk: &mut Sketch, survive: usize, remove: usize) -> Option<usize> {
    if !can_merge_points(sk, survive, remove) {
        return None;
    }
    for c in sk.curves.iter_mut() {
        c.kind.map_points(&|x| if x == remove { survive } else { x });
    }
    for k in sk.constraints.iter_mut() {
        k.kind.remap(&|x| Some(if x == remove { survive } else { x }), &Some);
    }
    let mut seen_coincident = std::collections::HashSet::new();
    sk.constraints.retain(|k| {
        if let ConstraintKind::Coincident { p, q } = k.kind {
            if p == q {
                return false;
            }
            let pair = if p <= q { (p, q) } else { (q, p) };
            return seen_coincident.insert(pair);
        }
        true
    });
    sk.remove_points(&[remove]);
    Some(if remove < survive { survive - 1 } else { survive })
}

/// [`connect_points_except`] for a command that joined none of its new points itself and keeps
/// no point indices.
fn connect_points(sk: &mut Sketch, first: usize, p: &Value) -> Result<Vec<String>> {
    connect_points_except(sk, first, p, &[], &mut [])
}

fn connect_points_remapping(sk: &mut Sketch, first: usize, p: &Value, remap: &mut [usize]) -> Result<Vec<String>> {
    connect_points_except(sk, first, p, &[], remap)
}

/// New points (index `first` on) that land on an existing point get merged into it when both
/// are plain points, or get a coincident constraint when either is special (origin, linked,
/// expression-driven, fixed, pattern/offset-owned); `connect: false` leaves them free.
/// A point placed by parameter expressions is never tied: it follows its expressions, and a
/// Coincident to where the expressions happened to come to at draw time conflicts with the
/// next parameter change (#10703).
///
/// The new points `joined` are left out: those the command has itself joined to an existing
/// point (a rectangle corner snapped to a model vertex, see [`join_snapped`]),
/// which are not joined again, to that point or to another at the same place. Any caller-owned
/// point indices in `remap` are updated whenever a merged point is removed.
fn connect_points_except(sk: &mut Sketch, first: usize, p: &Value, joined: &[usize], remap: &mut [usize]) -> Result<Vec<String>> {
    connect_points_keeping(sk, first, p, joined, &[], remap)
}

/// [`connect_points_except`], where the new points `keep` are never merged away: each gets a
/// coincident constraint instead, so a point made with an id the caller asked for keeps that
/// id (#24863).
fn connect_points_keeping(sk: &mut Sketch, first: usize, p: &Value, joined: &[usize], keep: &[usize], remap: &mut [usize]) -> Result<Vec<String>> {
    if !bool_(p, "connect").unwrap_or(true) {
        return Ok(Vec::new());
    }
    // The existing points by x, for a range lookup per new point.
    let mut old: Vec<(Vec2, usize)> = (0..first.min(sk.points.len())).filter_map(|i| Some((sk.point(i)?, i))).collect();
    old.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
    let mut ties = Vec::new();
    for q in first..sk.points.len() {
        if sk.points.get(q).is_some_and(|pt| pt.exprs.is_some()) || joined.contains(&q) {
            continue;
        }
        let Some(at) = sk.point(q) else { continue };
        let from = old.partition_point(|(o, _)| o.x < at.x - CONNECT_TOL);
        let hit =
            old.iter().skip(from).take_while(|(o, _)| o.x <= at.x + CONNECT_TOL).filter(|(o, _)| o.dist(at) < CONNECT_TOL).map(|(_, i)| *i).min();
        if let Some(o) = hit {
            ties.push((o, q));
        }
    }
    // Remove higher-indexed new points first so `o < first` and lower `q` indices stay valid.
    ties.sort_by_key(|a| std::cmp::Reverse(a.1));
    let mut cons = Vec::new();
    for (o, q) in ties {
        if let Some(survive_after) = if keep.contains(&q) { None } else { merge_points(sk, o, q) } {
            for idx in remap.iter_mut() {
                if *idx == q {
                    *idx = survive_after;
                } else if *idx > q {
                    *idx -= 1;
                }
            }
        } else {
            cons.push(add_c(sk, ConstraintKind::Coincident { p: o, q })?);
        }
    }
    Ok(cons)
}

/// The corners of an offset of lines and arcs belong to that offset alone: its curves keep them
/// fixed and nothing else may run through them. A new curve (index `first_curve` on) that was drawn
/// from such a corner gets a point of its own there, coincident with the corner. Returns the new
/// points and the constraints.
pub(super) fn untie_offset_corners(sk: &mut Sketch, first_curve: usize) -> Result<(Vec<usize>, Vec<String>)> {
    let corners: std::collections::BTreeSet<usize> = sk
        .offsets
        .iter()
        .filter_map(|o| o.topology.as_ref())
        .flat_map(|t| t.roles.iter().flat_map(|r| [&r.start, &r.end]))
        .filter_map(|id| sk.point_index(id))
        .collect();
    let mut own = std::collections::BTreeMap::new();
    for i in first_curve..sk.curves.len() {
        let used: Vec<usize> = corners.iter().copied().filter(|n| sk.curves.get(i).is_some_and(|c| c.kind.uses(*n))).collect();
        for n in used {
            let q = match own.get(&n) {
                Some(&q) => q,
                None => {
                    let q = sk.add_point(sk.point(n).unwrap_or_default(), None)?;
                    own.insert(n, q);
                    q
                }
            };
            if let Some(c) = sk.curves.get_mut(i) {
                c.kind.map_points(&|x| if x == n { q } else { x });
            }
        }
    }
    let mut cons = Vec::new();
    for (&n, &q) in &own {
        cons.push(add_c(sk, ConstraintKind::Coincident { p: n, q })?);
    }
    Ok((own.into_values().collect(), cons))
}

/// [`edit`] for a drawing command that does not connect the points it adds, with a step returning
/// (curve ids, constraint ids): see [`untie_offset_corners`].
pub(super) fn edit_untied(
    s: &mut Session,
    p: &Value,
    cmd: &str,
    f: impl FnOnce(&mut Sketch, &mut solidcraft_doc::Document) -> Result<(Vec<String>, Vec<String>)>,
) -> Result<((Vec<String>, Vec<String>), Value)> {
    edit(s, p, cmd, false, |sk, doc| {
        let first_curve = sk.curves.len();
        let (curves, mut cons) = f(sk, doc)?;
        cons.extend(untie_offset_corners(sk, first_curve)?.1);
        Ok((curves, cons))
    })
}

/// `edit` for drawing commands whose step returns (curve ids, constraint ids): the points it
/// adds are connected to the existing points they land on (see [`connect_points_except`]).
pub(super) fn draw(
    s: &mut Session,
    p: &Value,
    cmd: &str,
    f: impl FnOnce(&mut Sketch, &mut solidcraft_doc::Document) -> Result<(Vec<String>, Vec<String>)>,
) -> Result<((Vec<String>, Vec<String>), Value)> {
    draw_leaving(s, p, cmd, |sk, doc| f(sk, doc).map(|(curves, cons)| (curves, cons, Vec::new())))
}

/// [`draw`], where the new points `f` returns last are not joined to the points they land on:
/// points the drawing already holds in place, which a coincident would only repeat.
fn draw_leaving(
    s: &mut Session,
    p: &Value,
    cmd: &str,
    f: impl FnOnce(&mut Sketch, &mut solidcraft_doc::Document) -> Result<(Vec<String>, Vec<String>, Vec<usize>)>,
) -> Result<((Vec<String>, Vec<String>), Value)> {
    edit(s, p, cmd, false, |sk, doc| {
        let (first, first_curve) = (sk.points.len(), sk.curves.len());
        let (curves, mut cons, held) = f(sk, doc)?;
        let (mut own, tied) = untie_offset_corners(sk, first_curve)?;
        own.extend(held);
        cons.extend(connect_points_except(sk, first, p, &own, &mut [])?);
        cons.extend(tied);
        drop_implied_axes(sk, &mut cons);
        Ok((curves, cons))
    })
}

/// A point argument: `[x, y]` (new point), a point reference string, or `{at, ref}`.
#[derive(Clone)]
pub(super) enum PArg {
    At(Vec2),
    Ref(usize, Vec2),
}

impl PArg {
    pub(super) fn pos(&self) -> Vec2 {
        match self {
            PArg::At(p) | PArg::Ref(_, p) => *p,
        }
    }
    pub(super) fn idx(&self) -> Option<usize> {
        match self {
            PArg::Ref(i, _) => Some(*i),
            PArg::At(_) => None,
        }
    }
}

pub(super) fn parg_in(sk: &mut Sketch, doc: &solidcraft_doc::Document, v: &Value, cmd: &str, paper: bool) -> Result<PArg> {
    if let Some(p) = vec2(v) {
        return Ok(PArg::At(p));
    }
    if let Some((at, exprs)) = expr_point_in(doc, sk, v, cmd, paper)? {
        return Ok(match exprs {
            Some(exprs) => PArg::Ref(add_placed_point(sk, at, exprs, None)?, at),
            None => PArg::At(at),
        });
    }
    let r = match v {
        Value::String(r) => Some(r.as_str()),
        Value::Object(o) => o.get("ref").and_then(Value::as_str),
        _ => None,
    };
    if let Some(r) = r {
        let i = sk.resolve_point(r).ok_or_else(|| bad(cmd, format!("unknown sketch point `{r}`")))?;
        return Ok(PArg::Ref(i, sk.point(i).unwrap_or_default()));
    }
    if let Some(at) = v.get("at").and_then(vec2) {
        return Ok(PArg::At(at));
    }
    Err(bad(cmd, POINT_ARG_MUST))
}

/// Model-only point parser retained for commands that do not admit sheet sketches.
pub(super) fn req_parg(sk: &mut Sketch, doc: &solidcraft_doc::Document, p: &Value, k: &str, cmd: &str) -> Result<PArg> {
    req_parg_in(sk, doc, p, k, cmd, false)
}

pub(super) fn req_parg_in(sk: &mut Sketch, doc: &solidcraft_doc::Document, p: &Value, k: &str, cmd: &str, paper: bool) -> Result<PArg> {
    parg_in(sk, doc, p.get(k).ok_or_else(|| bad(cmd, format!("missing `{k}`")))?, cmd, paper)
}

const POINT_MUST: &str = "a point's coordinates must be numbers or expressions over the design's parameters";

/// What a rectangle's corner must be, when it is a snap that names no point (see `corner_or_snap`).
pub(crate) const CORNER_MUST: &str = "must be a point [x, y] or a snap: \"mid:<line>\", \"on:<curve>:x,y\", \"x:<a>+<b>:x,y\", \"vertex:x,y,z\", {vertex: [x,y,z]} or {on_edge: [x,y,z]}";

/// What a point argument must be, when it is none of the forms [`parg`] reads.
const POINT_ARG_MUST: &str = "a point must be [x, y] of numbers (each below 1e9 in size), a point id like \"l1.end\", or {at, ref}";

/// Whether `v` is a point argument [`parg`] reads, looking only at the JSON: what the design
/// decides (an unknown point id, an expression naming no parameter) stays the handler's. `snaps`:
/// the command also reads the forms `sketch_project::snap_points` rewrites first (`{vertex}`,
/// `{on_edge}`). The error is the handler's message.
pub(crate) fn point_arg_form(v: &Value, snaps: bool) -> std::result::Result<(), &'static str> {
    if snaps && (v.get("vertex").and_then(vec3).is_some() || v.get("on_edge").and_then(vec3).is_some()) {
        return Ok(());
    }
    if vec2(v).is_some() {
        return Ok(());
    }
    if let Some([x, y]) = v.as_array().map(Vec::as_slice)
        && (x.is_string() || y.is_string())
    {
        // The coordinates `expr_point` reads: a finite number, or text that isn't blank.
        let coordinate = |c: &Value| match c {
            Value::Number(n) => n.as_f64().and_then(crate::params::finite).is_some(),
            Value::String(e) => !e.trim().is_empty() && e.len() <= 4096,
            _ => false,
        };
        return if coordinate(x) && coordinate(y) { Ok(()) } else { Err(POINT_MUST) };
    }
    let named = match v {
        Value::String(_) => true,
        Value::Object(o) => o.get("ref").is_some_and(Value::is_string),
        _ => false,
    };
    if named || v.get("at").and_then(vec2).is_some() { Ok(()) } else { Err(POINT_ARG_MUST) }
}

/// A point given as `[x, y]` with a coordinate typed as text: where it is now and, when a
/// coordinate names a parameter or another point, the expressions that place it (none: a
/// plain point).
fn expr_point_in(doc: &solidcraft_doc::Document, sk: &Sketch, v: &Value, cmd: &str, paper: bool) -> Result<Option<(Vec2, Option<PointExprs>)>> {
    let Some([x, y]) = v.as_array().map(Vec::as_slice) else { return Ok(None) };
    if !x.is_string() && !y.is_string() {
        return Ok(None);
    }
    let (px, ex) = point_number_in(doc, sk, x, cmd, "point x", POINT_MUST, paper)?;
    let (py, ey) = point_number_in(doc, sk, y, cmd, "point y", POINT_MUST, paper)?;
    let exprs = (ex.is_some() || ey.is_some()).then_some(PointExprs { x: ex, y: ey });
    Ok(Some((Vec2::new(px, py), exprs)))
}

/// A point's coordinate typed as text: a number, or an expression over the design's
/// parameters and the sketch's other points (`p1.x`). The expression is kept when it names
/// a parameter or a point, so that the point follows them.
fn point_number_in(
    doc: &solidcraft_doc::Document,
    sk: &Sketch,
    v: &Value,
    cmd: &str,
    key: &str,
    must: &str,
    paper: bool,
) -> Result<(f64, Option<String>)> {
    match v {
        Value::Number(n) => {
            let x = n.as_f64().and_then(crate::params::finite).ok_or_else(|| bad(cmd, must))?;
            Ok((x, None))
        }
        Value::String(e) if !e.trim().is_empty() && e.len() <= 4096 => {
            // A coordinate typed as `x = 5 mm` defines the parameter `x` (#4071), which can't read a
            // point's coordinate. A drawing sheet defines no parameters of the design.
            let defines = solidcraft_doc::expr::definition(e.trim());
            if defines.is_some() && paper {
                return Err(bad(cmd, format!("{key}: a sheet sketch cannot define source parameters; give the coordinate alone")));
            }
            if let Some((name, rhs)) = defines
                && !solidcraft_doc::expr::point_members(rhs).is_empty()
            {
                return Err(bad(cmd, format!("{key}: a parameter cannot read a point's coordinate; give `{rhs}` without `{name} =`")));
            }
            let e = if paper { e.trim().to_string() } else { doc.with_design_unit(e.trim(), Kind::Length) };
            match crate::cmd::features::typed(&e).and_then(|()| doc.eval_point_expr(sk, &e)) {
                Ok(x) => {
                    let x = crate::params::finite(x).ok_or_else(|| bad(cmd, must))?;
                    // The expression is kept when it names a parameter or a point, or defines a
                    // parameter, so the point follows them.
                    let follows =
                        defines.is_some() || !solidcraft_doc::expr::references(&e).is_empty() || !solidcraft_doc::expr::point_members(&e).is_empty();
                    Ok((x, follows.then_some(e)))
                }
                // Say what is wrong with it (an unknown parameter, a length where an angle goes).
                Err(error) => Err(bad(cmd, format!("{key}: {error}"))),
            }
        }
        _ => Err(bad(cmd, must)),
    }
}

/// A new point placed by parameters: fixed where its expressions come to, and moved there
/// again whenever the parameters change.
pub(super) fn add_placed_point(sk: &mut Sketch, at: Vec2, exprs: PointExprs, id: Option<&str>) -> Result<usize> {
    let i = sk.add_point(at, id)?;
    place_point(sk, Some(&i), exprs);
    Ok(i)
}

pub(super) fn curve_ref(sk: &Sketch, v: Option<&Value>, cmd: &str, what: &str) -> Result<usize> {
    let id = v.and_then(Value::as_str).ok_or_else(|| bad(cmd, format!("`{what}` must be a curve id")))?;
    sk.curve_index(id).ok_or_else(|| bad(cmd, format!("unknown sketch curve `{id}`")))
}

/// A line a constraint refers to: a curve id, or `x` / `y` for the sketch's own axes (a curve
/// with that id wins). An axis becomes the sketch's linked construction line on it
/// ([`Sketch::sketch_axis_line`]), added on first use and reported in `created`.
pub(super) fn line_or_axis_ref(sk: &mut Sketch, v: Option<&Value>, cmd: &str, what: &str) -> Result<usize> {
    let id = v.and_then(Value::as_str).ok_or_else(|| bad(cmd, format!("`{what}` must be a curve id, or x / y for a sketch axis")))?;
    curve_or_axis(sk, id)?.ok_or_else(|| bad(cmd, format!("unknown sketch curve `{id}` (x and y name the sketch's own axes)")))
}

/// Curve `id`, or the line of sketch axis `id` (see [`line_or_axis_ref`]); `None` when neither.
fn curve_or_axis(sk: &mut Sketch, id: &str) -> Result<Option<usize>> {
    match sk.curve_index(id) {
        Some(c) => Ok(Some(c)),
        None => Ok(sk.sketch_axis_line(id)?),
    }
}

pub(super) fn point_ref(sk: &Sketch, v: Option<&Value>, cmd: &str, what: &str) -> Result<usize> {
    let id = v.and_then(Value::as_str).ok_or_else(|| bad(cmd, format!("`{what}` must be a point reference")))?;
    sk.resolve_point(id).ok_or_else(|| bad(cmd, format!("unknown sketch point `{id}`")))
}

pub(super) fn ids_of(sk: &Sketch, curves: &[usize]) -> Vec<String> {
    curves.iter().filter_map(|c| sk.curves.get(*c).map(|c| c.id.clone())).collect()
}

pub(super) fn add_c(sk: &mut Sketch, k: ConstraintKind) -> Result<String> {
    Ok(sk.add_constraint(k, None)?)
}

pub(super) fn mark_construction(sk: &mut Sketch, curves: &[usize], p: &Value) {
    if bool_(p, "construction").unwrap_or(false) {
        for c in curves {
            if let Some(cu) = sk.curves.get_mut(*c) {
                cu.construction = true;
            }
        }
    }
}

/// What a command added to a sketch: the ids of the points, curves, constraints and dimensions
/// in `after` that `before` does not have (`None`: a new sketch), in creation order, plus the
/// 3D curves (`wires`) when there are any. Ids are stable and never reused in a sketch, so they
/// can be used in later commands (`sketch.dimension`, `sketch.constraint.*`, `sketch.delete`…).
pub(crate) fn created(before: Option<&Sketch>, after: &Sketch) -> Value {
    use std::collections::HashSet;
    let empty = Sketch::new();
    let before = before.unwrap_or(&empty);
    let old: HashSet<&str> = before
        .points
        .iter()
        .map(|x| x.id.as_str())
        .chain(before.curves.iter().map(|x| x.id.as_str()))
        .chain(before.constraints.iter().map(|x| x.id.as_str()))
        .chain(before.wires.iter().map(|x| x.id.as_str()))
        .chain(before.wire_constraints.iter().map(|x| x.id.as_str()))
        .collect();
    let new = |id: &&str| !old.contains(*id);
    let points: Vec<&str> = after.points.iter().map(|x| x.id.as_str()).filter(new).collect();
    let curves: Vec<&str> = after.curves.iter().map(|x| x.id.as_str()).filter(new).collect();
    let (dims, cons): (Vec<_>, Vec<_>) = after.constraints.iter().filter(|c| new(&c.id.as_str())).partition(|c| c.kind.is_dimension());
    let ids = |v: Vec<&solidcraft_sketch::Constraint>| v.into_iter().map(|c| c.id.clone()).collect::<Vec<_>>();
    let wires: Vec<String> = after.wires.iter().map(|x| x.id.as_str()).filter(new).map(str::to_string).collect();
    let owned = |v: Vec<&str>| v.into_iter().map(str::to_string).collect::<Vec<_>>();
    // 3D constraints (#10608) are constraints too.
    // 3D constraints and dimensions (#10608) are listed as the planar ones are.
    let (mut constraints, mut dimensions) = (ids(cons), ids(dims));
    for c in after.wire_constraints.iter().filter(|c| new(&c.id.as_str())) {
        if c.kind.is_dimension() { &mut dimensions } else { &mut constraints }.push(c.id.clone());
    }
    let out = Created { points: owned(points), curves: owned(curves), constraints, dimensions, wires };
    serde_json::to_value(out).unwrap_or_default()
}

/// The reply of a line, circle or arc: what `result` gives, built from [`DrawResult`].
fn draw_reply(out: (Vec<String>, Vec<String>), info: Value) -> Result<Value> {
    let reply = DrawResult { curves: out.0, constraints: out.1, sketch: info, created: None, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

pub(super) fn result(sk_out: (Vec<String>, Vec<String>), info: Value) -> Value {
    json!({"curves": sk_out.0, "constraints": sk_out.1, "sketch": info})
}

// ---------------------------------------------------------------------------------------------
// Sketch lifecycle

pub(crate) fn author_path_for_rebind(s: &Session, feature: &solidcraft_doc::Feature, p: &Value, cmd: &str) -> Result<Vec<u64>> {
    let mut saved = None;
    if let FeatureKind::Sketch { plane, .. } = &feature.kind {
        let mut plane = plane;
        loop {
            match plane {
                PlaneRef::Offset { base, .. }
                | PlaneRef::Attached { base, .. }
                | PlaneRef::ThroughPoint { base, .. }
                | PlaneRef::AtAngle { base, .. }
                | PlaneRef::Flipped { base, .. } => plane = base,
                PlaneRef::Face { anchor: Some(anchor), .. } => {
                    saved = Some(anchor.author_path.clone());
                    break;
                }
                _ => break,
            }
        }
    }
    let path = if let Some(value) = p.get("author_path") {
        value
            .as_array()
            .filter(|path| path.len() <= 64)
            .ok_or_else(|| bad(cmd, "author_path must contain at most64 ids"))?
            .iter()
            .map(|id| id.as_u64().filter(|id| *id != 0).ok_or_else(|| bad(cmd, "invalid author_path id")))
            .collect::<Result<Vec<_>>>()?
    } else if let Some(path) = saved {
        path
    } else if feature.component == s.active_component && s.active_occurrence_path.is_some() {
        s.active_occurrence_path.clone().unwrap_or_default()
    } else {
        let placements = super::component::properties::placements(&s.placed_document(), cmd)?;
        let paths: Vec<_> = placements.into_iter().filter(|(component, _, _)| *component == feature.component).map(|(_, path, _)| path).collect();
        if paths.len() != 1 {
            return Err(bad(cmd, "sketch author placement is ambiguous; provide exact author_path or activate the intended occurrence"));
        }
        paths.into_iter().next().ok_or_else(|| bad(cmd, "sketch author placement is missing"))?
    };
    if feature.component != 0 && path.is_empty() {
        return Err(bad(cmd, "a component sketch needs an explicit complete author_path"));
    }
    solidcraft_doc::EmbossFace::component_frame(&s.placed_document(), feature.component, &path)?;
    Ok(path)
}

/// The message for a `plane` that is none of the forms [`plane_ref`] takes.
pub(crate) const PLANE_REF_FORMS: &str = "`plane` must be XY, XZ, YZ, a construction plane name or id, or an object";

/// An explicit plane object `{origin?, x_dir, y_dir}` as [`plane_ref`] reads it before it looks at
/// the design, or its message. A missing origin is the world origin; one that is given but is not
/// three numbers (an expression, a number with a unit) is an error, not a silent [0, 0, 0].
pub(crate) fn custom_plane_form(v: &Value) -> std::result::Result<Plane, &'static str> {
    let origin = match v.get("origin") {
        None | Some(Value::Null) => Vec3::ZERO,
        Some(o) => vec3(o).ok_or("plane `origin` must be three numbers [x, y, z] in mm")?,
    };
    let x = plane_direction(v, "x_dir", "plane needs x_dir", "plane `x_dir` must be three numbers [x, y, z]: only `origin` takes expressions")?;
    let y = plane_direction(v, "y_dir", "plane needs y_dir", "plane `y_dir` must be three numbers [x, y, z]: only `origin` takes expressions")?;
    Plane::new(origin, x, y).ok_or("degenerate plane")
}

/// A plane's `x_dir` or `y_dir`: three numbers. Absent, it is `missing`; given as something else
/// (an expression), `not_numbers`, so the message names what is wrong rather than "needs" it (#19965).
fn plane_direction(v: &Value, key: &str, missing: &'static str, not_numbers: &'static str) -> std::result::Result<Vec3, &'static str> {
    match v.get(key) {
        None | Some(Value::Null) => Err(missing),
        Some(d) => direction3(d).ok_or(not_numbers),
    }
}

/// An explicit plane whose origin has length expressions (`{origin: ["0 mm", "station", 0], x_dir,
/// y_dir}`, #8192): kept as expressions where they name parameters, so the sketch follows them.
fn expressed_plane(s: &Session, v: &Value, cmd: &str) -> Result<PlaneRef> {
    let origin = super::features::point_param(s, v, "origin", cmd)?.unwrap_or_default();
    let mut at = [0.0; 3];
    for (slot, e) in at.iter_mut().zip(&origin) {
        *slot = crate::cmd::features::typed_value(&s.doc, e, Kind::Length).map_err(|err| bad(cmd, format!("plane origin: {err}")))?;
    }
    let mut numbers = v.clone();
    numbers["origin"] = json!(at);
    let plane = custom_plane_form(&numbers).map_err(|why| bad(cmd, why))?;
    if origin.iter().all(|e| solidcraft_doc::expr::is_literal(e)) {
        return Ok(PlaneRef::Custom { plane });
    }
    Ok(PlaneRef::Placed { origin, x_dir: plane.x, y_dir: plane.y })
}

/// [`plane_ref`] for the commands whose explicit plane has an origin of numbers only
/// (`canvas.insert`, `canvas.decal`, the browser's): length expressions are refused as before.
pub(super) fn plane_ref_numbers(s: &Session, p: &Value, cmd: &str) -> Result<PlaneRef> {
    plane_ref_numbers_with(s, p, cmd, face::IndexMode::Exact)
}

/// [`plane_ref_numbers`], with how a face pick's index is read ([`face::IndexMode`]).
pub(super) fn plane_ref_numbers_with(s: &Session, p: &Value, cmd: &str, index: face::IndexMode) -> Result<PlaneRef> {
    if let Some(v @ Value::Object(o)) = p.get("plane")
        && !o.contains_key("face")
    {
        custom_plane_form(v).map_err(|why| bad(cmd, why))?;
    }
    plane_ref_with(s, p, cmd, index)
}

pub(super) fn plane_ref(s: &Session, p: &Value, cmd: &str) -> Result<PlaneRef> {
    plane_ref_with(s, p, cmd, face::IndexMode::Exact)
}

fn plane_ref_with(s: &Session, p: &Value, cmd: &str, index: face::IndexMode) -> Result<PlaneRef> {
    let base = match p.get("plane") {
        None => PlaneRef::Origin { name: "XY".into() },
        // An origin plane, or a construction plane by name or id.
        Some(v @ (Value::String(_) | Value::Number(_))) => super::features::plane_param(s, Some(v), cmd)?,
        Some(v @ Value::Object(o)) => {
            if o.contains_key("face") {
                face::capture_with(s, v, cmd, index)?
            } else if o.get("origin").is_some_and(|origin| origin.as_array().is_some_and(|a| a.iter().any(Value::is_string))) {
                expressed_plane(s, v, cmd)?
            } else {
                PlaneRef::Custom { plane: custom_plane_form(v).map_err(|why| bad(cmd, why))? }
            }
        }
        _ => return Err(bad(cmd, PLANE_REF_FORMS)),
    };
    // An offset given that is no number or expression is refused, never a plane with no offset.
    let offset = match p.get("offset") {
        None | Some(Value::Null) => None,
        Some(Value::String(t)) if t.trim().is_empty() => None,
        given => Some(expr(p, "offset").ok_or_else(|| bad(cmd, format!("`offset` {}", crate::params::expr_problem(given))))?),
    };
    if let Some(e) = &offset {
        crate::cmd::features::typed(e).map_err(|why| bad(cmd, format!("offset: {why}")))?;
    }
    Ok(match offset {
        Some(d) => PlaneRef::Offset { base: Box::new(base), distance: d },
        None => base,
    })
}

/// `frame` of `sketch.create` and `sketch.redefine` (#6000): which coordinates an explicit
/// `{origin, x_dir, y_dir}` plane is in, `world` (the default) or the component's own. `None`
/// for a named plane or a face, which are where they are.
pub(super) fn plane_frame(p: &Value, cmd: &str) -> Result<Option<&'static str>> {
    let explicit = p.get("plane").is_some_and(Value::is_object) && !face::is_face(p);
    let frame = match p.get("frame") {
        None | Some(Value::Null) => None,
        Some(Value::String(f)) if f == "world" => Some("world"),
        Some(Value::String(f)) if f == "component" => Some("component"),
        Some(_) => return Err(bad(cmd, "`frame` must be \"world\" or \"component\"")),
    };
    match (explicit, frame) {
        (true, f) => Ok(Some(f.unwrap_or("world"))),
        (false, None) => Ok(None),
        (false, Some(_)) => {
            Err(bad(cmd, "`frame` is for an explicit plane {origin, x_dir, y_dir}: a named plane is the component's own, and a face is where it is"))
        }
    }
}

/// The note a reply carries when a world plane went into a moved or turned component
/// (`placement`: that component's) for an explicit plane read in `frame`, where it differs from
/// the component's own.
pub(super) fn frame_note(frame: Option<&str>, placement: &solidcraft_doc::Mat) -> Option<&'static str> {
    (frame == Some("world") && !solidcraft_doc::is_identity(placement)).then_some(
        "the plane was read in world coordinates and the component is moved or turned, so it is stored at that world place in the component; frame: \"component\" reads it in the component's own coordinates",
    )
}

/// The reply's `frame` for an explicit plane, with a note when a world plane went into a moved
/// or turned component (`placement`: that component's), where it differs from the component's own.
fn frame_reply(out: &mut CreateResult, frame: Option<&str>, placement: &solidcraft_doc::Mat) {
    let Some(frame) = frame else { return };
    out.frame = Frame::named(frame);
    out.note = frame_note(Some(frame), placement).map(str::to_string);
}

fn create_sketch(s: &mut Session, p: &Value) -> Result<Value> {
    reply("sketch.create", new_sketch(s, p)?)
}

/// What `sketch.create` makes, from its parameters.
fn new_sketch(s: &mut Session, p: &Value) -> Result<CreateResult> {
    let cmd = "sketch.create";
    s.requested_sketch_view(p, cmd)?;
    // These name the plane, so they belong inside `plane`. Next to it they were ignored and the
    // sketch went to XY (or the plane given) without a word.
    for (key, example) in [
        ("face", r#"{"plane": {"face": [x, y, z]}}"#),
        ("origin", r#"{"plane": {"origin": [x, y, z], "x_dir": [..], "y_dir": [..]}}"#),
        ("x_dir", r#"{"plane": {"origin": [x, y, z], "x_dir": [..], "y_dir": [..]}}"#),
        ("y_dir", r#"{"plane": {"origin": [x, y, z], "x_dir": [..], "y_dir": [..]}}"#),
    ] {
        if p.get(key).is_some() {
            return Err(bad(cmd, format!("`{key}` belongs inside `plane`: {example}")));
        }
    }
    let activate = match p.get("activate_part") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(on)) => *on,
        Some(_) => return Err(bad(cmd, "`activate_part` must be true or false")),
    };
    let frame = plane_frame(p, cmd)?;
    // On a face of another component's body, `activate_part` activates that component at the
    // picked placement first, as `component.activate` would, and the sketch is made there. It
    // stays active, as after an explicit activate, so what is built from the sketch lands in the
    // same part. On an error the active component goes back to what it was.
    let owner = match p.get("plane") {
        Some(value) if activate && face::is_face(p) => {
            // Only the face's owner is read here: the component active now is not the one the
            // sketch is made in, so it is not checked as the author (an exploded view may move
            // it, #31065). The root stands in for it while the face is found.
            let active = (s.active_component, s.active_occurrence_path.take());
            s.active_component = 0;
            let found = plane_ref(s, p, cmd).and_then(|plane| face::pick_owner(s, value, &plane, cmd));
            (s.active_component, s.active_occurrence_path) = active;
            found?
        }
        _ => None,
    };
    let Some((component, path)) = owner.filter(|(component, _)| *component != s.active_component) else {
        let plane = plane_ref(s, p, cmd)?;
        return create_sketch_on(s, p, plane, frame, cmd);
    };
    let before = (s.active_component, s.active_occurrence_path.clone());
    s.active_component = component;
    s.active_occurrence_path = (!path.is_empty()).then(|| path.clone());
    s.revision += 1;
    let made = plane_ref(s, p, cmd).and_then(|plane| create_sketch_on(s, p, plane, frame, cmd));
    match made {
        Ok(mut out) => {
            out.activated = Some(Activated { component, path });
            Ok(out)
        }
        Err(error) => {
            (s.active_component, s.active_occurrence_path) = before;
            Err(error)
        }
    }
}

/// The rest of `sketch.create` once the active component is settled: `flip`, the sketch, the reply's `frame`.
fn create_sketch_on(s: &mut Session, p: &Value, mut plane: PlaneRef, frame: Option<&str>, cmd: &str) -> Result<CreateResult> {
    if let Some(about_y) = flip_param(s, &s.model.state(), p, &plane, cmd)? {
        plane = PlaneRef::Flipped { base: Box::new(plane), about_y };
    }
    let mut out = sketch_on_plane(s, p, plane, None)?;
    frame_reply(&mut out, frame, &s.active_component_frame());
    Ok(out)
}

/// Evaluate the local attachment on the model `st` in the same placement on create and redefine.
pub(super) fn resolve_attached_frame(s: &Session, st: &solidcraft_doc::ModelState, plane: &PlaneRef) -> Result<cad_values::Plane> {
    let doc = s.design_document();
    let frame = s.active_component_frame();
    let mut state = solidcraft_doc::state_in_frame_at(&doc, st, s.active_component, frame)?;
    plane.frame_attachment(&doc, &mut state, s.active_component, &frame)?;
    Ok(doc.resolve_plane_in(&s.doc.evaluation_values(), plane, 0, s.active_component, Some(&state))?)
}

/// `flip` of `sketch.create`: `None` keeps the plane's own side, otherwise the axis to turn
/// about (`true`: about y when the plane's y axis points upward, so it stays up, else about x).
/// The plane is found on the model `st`.
pub(super) fn flip_param(s: &Session, st: &solidcraft_doc::ModelState, p: &Value, plane: &PlaneRef, cmd: &str) -> Result<Option<bool>> {
    let about_y = match p.get("flip") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => return Ok(None),
        Some(Value::String(a)) if a.eq_ignore_ascii_case("x") => false,
        Some(Value::String(a)) if a.eq_ignore_ascii_case("y") => true,
        Some(Value::Bool(true)) => {
            let vals = s.doc.evaluation_values();
            let resolved = s.doc.resolve_plane_in(&vals, plane, 0, s.active_component, Some(st))?;
            resolved.y.z > 1e-9
        }
        Some(_) => return Err(bad(cmd, "`flip` must be true, false, \"x\" or \"y\"")),
    };
    if face::is_face(p) {
        return Err(bad(cmd, "`flip` is for origin, construction and explicit planes; a face already faces outward"));
    }
    Ok(Some(about_y))
}

/// Used only by face Extrude/Revolve/Sweep/PressPull, preserving pre-certificate linked profiles.
/// `clicked` is where the user picked the face, in its body's own coordinates.
pub(super) fn create_face_profile(s: &mut Session, p: &Value, body: &str, index: usize, clicked: Vec3) -> Result<Value> {
    let value = p.get("plane").ok_or_else(|| bad("face profile", "missing picked face plane"))?;
    let plane = face::capture_internal(s, value, "face profile", Some(clicked))?;
    create_sketch_with_plane(s, p, plane, Some((body, index, clicked)))
}

pub(super) fn create_sketch_with_plane(s: &mut Session, p: &Value, plane: PlaneRef, internal_body: Option<(&str, usize, Vec3)>) -> Result<Value> {
    reply("sketch.create", sketch_on_plane(s, p, plane, internal_body)?)
}

/// A new sketch on `plane`, as `sketch.create` replies.
pub(super) fn sketch_on_plane(s: &mut Session, p: &Value, plane: PlaneRef, internal_body: Option<(&str, usize, Vec3)>) -> Result<CreateResult> {
    sketch_on_plane_with_translation(s, p, plane, internal_body, None)
}

pub(super) fn sketch_on_plane_with_translation(
    s: &mut Session,
    p: &Value,
    mut plane: PlaneRef,
    internal_body: Option<(&str, usize, Vec3)>,
    translation: Option<Vec3>,
) -> Result<CreateResult> {
    let sketching_view = s.requested_sketch_view(p, "sketch.create")?;
    // The new sketch is inserted at the history marker, after all the evaluated features.
    let before = entry_point(s, Default::default());
    if face::is_face(p) {
        face::capture_positions(s, &plane)?;
    }
    // A translated canvas trace already has its anchor's captured placement in this frame.
    // Capturing it again would discard any motion of the part since the sketch was drawn.
    if translation.is_none() || super::clipboard::external_plane_placement(&mut plane, |_| false).is_none_or(|slot| slot.is_none()) {
        solidcraft_doc::capture_sketch_plane_placement(&s.design_document(), &mut plane, s.active_component, &s.active_component_frame())?;
    }
    // Validate the plane resolves.
    let vals = s.doc.evaluation_values();
    s.doc.resolve_plane_in(&vals, &plane, 0, s.active_component, Some(&s.model.state()))?;
    let name = str_(p, "name");
    let mut sketch = Sketch::new();
    sketch.plane_translation = translation;
    let mut kind = FeatureKind::Sketch { plane, sketch };
    if translation.is_none() && !face::is_face(p) {
        super::component::to_active_frame(s, &mut kind);
    }
    let comp = s.active_component;
    if p.get("attachment").is_some_and(|v| !v.is_null())
        && let FeatureKind::Sketch { plane, .. } = &mut kind
    {
        super::construct::attach(s, p, "sketch.create", plane)?;
        resolve_attached_frame(s, &s.model.state(), plane)?;
    }
    let id = s.doc_mut().add_feature_in(kind, name, comp)?;
    s.active_sketch = Some(id);
    if !s.selection.is_empty() {
        let mut selection = Vec::with_capacity(s.selection.len());
        for item in std::mem::take(&mut s.selection) {
            let item = item.in_edited_sketch(s);
            if !selection.contains(&item) {
                selection.push(item);
            }
        }
        s.selection = selection;
    }
    s.sketching_view = Some(sketching_view);
    s.sketch_entry = Some(SketchEntry { sketch: id, ..before });
    let name = s.doc.feature(id).map(|f| f.name.clone()).unwrap_or_default();
    // Sketching on a face projects the face's edges (unless turned off).
    let face = p.get("plane").and_then(|v| v.get("face")).and_then(vec3);
    let mut link = None;
    if let Some(at) = face
        && bool_(p, "project_edges").unwrap_or(s.auto_project)
    {
        link = super::sketch_project::auto_project_face(s, id, at)?;
        if link.is_none()
            && let Some((body, index, clicked)) = internal_body
        {
            link = Some(super::sketch_project::project_internal_face(s, id, body, (index, clicked))?);
        }
        if s.project_construction
            && let Some(link) = &link
        {
            super::sketch_project::construct_link(s, id, link)?;
        }
    }
    let attachment = s.doc.feature(id).and_then(|feature| match &feature.kind {
        FeatureKind::Sketch { plane, .. } => Some(if face::anchor(plane).is_some() {
            Attachment::ExactFace
        } else if internal_body.is_some() {
            Attachment::InternalLegacyFace
        } else {
            Attachment::Fixed
        }),
        _ => None,
    });
    Ok(CreateResult {
        sketch: id,
        sketching_view,
        name,
        projected: link,
        attachment,
        frame: None,
        note: None,
        activated: None,
        param_warnings: Vec::new(),
    })
}

fn edit_sketch(s: &mut Session, p: &Value) -> Result<Value> {
    let sketching_view = s.requested_sketch_view(p, "sketch.edit")?;
    let requested = p
        .get("restore_marker")
        .map(|v| {
            crate::schema::sketch::EditMarker::read(v)
                .ok_or_else(|| bad("sketch.edit", "`restore_marker` must be a nonnegative timeline position, null or false"))
        })
        .transpose()?;
    if let Some(crate::schema::sketch::EditMarker::Restore(Some(m))) = requested
        && m > s.doc.features.len()
    {
        return Err(bad("sketch.edit", "`restore_marker` is past the end of the timeline"));
    }
    let key = match p.get("sketch") {
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(x)) => x.clone(),
        _ => return Err(bad("sketch.edit", "`sketch` must be an id or a name")),
    };
    let f = super::features::sketch_or_feature(s, &key, "sketch.edit")?.ok_or_else(|| bad("sketch.edit", format!("no sketch `{key}`")))?;
    if !matches!(f.kind, FeatureKind::Sketch { .. }) {
        return Err(bad("sketch.edit", format!("`{key}` is not a sketch")));
    }
    let (id, name, component) = (f.id, f.name.clone(), f.component);
    let authored_path = match &f.kind {
        FeatureKind::Sketch { plane, .. } => face::anchor(plane).map(|anchor| anchor.author_path.clone()),
        _ => None,
    };
    if let Some(path) = authored_path {
        solidcraft_doc::EmbossFace::component_frame(&s.placed_document(), component, &path)
            .map_err(|error| bad("sketch.edit", format!("{error}; explicitly rebind the author placement before editing")))?;
        s.active_component = component;
        s.active_occurrence_path = (!path.is_empty()).then_some(path);
    }
    // A worker starts with an empty undo history. Re-entering the open sketch gives Cancel a
    // boundary in that history, while Finish still compares against the model before the edit.
    // An entry that follows a step has no place in an empty history either, whatever its length
    // says: the undo limit can have counted it down to nothing.
    let continuing = s.sketch_entry.as_ref().filter(|entry| entry.sketch == id && s.active_sketch == Some(id));
    if continuing.is_none_or(|entry| entry.undo_len > s.undo.len() || (entry.undo_top.is_some() && s.undo.is_empty())) {
        let restore_marker = match (requested, continuing) {
            (Some(crate::schema::sketch::EditMarker::Restore(marker)), _) => Some(marker),
            (Some(crate::schema::sketch::EditMarker::InPlace), _) => None,
            (None, Some(entry)) => entry.restore_marker,
            // Left out: features the timeline evaluates after the sketch would be rebuilt by
            // every sketch command (their fingerprints chain through it, #14010). Roll to the
            // sketch for the edit and come back on Finish or Cancel, as the app's Edit Sketch
            // does, so they are rebuilt once.
            (None, None) => {
                let end = s.doc.marker.unwrap_or(s.doc.features.len()).min(s.doc.features.len());
                s.doc.feature_index(id).filter(|&index| index + 1 < end).map(|_| s.doc.marker)
            }
        };
        let worked = continuing.map_or_else(|| super::working_features(s), |entry| (*entry.working_features).clone());
        let failed_features = continuing.map_or_else(|| std::sync::Arc::new(super::failed_features(s)), |entry| entry.failed_features.clone());
        let warned = continuing.map_or_else(|| Some(std::sync::Arc::new(WarnedFeature::before(&s.model.results))), |entry| entry.warned.clone());
        let model = continuing.map_or_else(|| restore_marker.map(|_| s.model.state()), |entry| entry.model.clone());
        let mut entry =
            SketchEntry { sketch: id, restore_marker, edit_redo_len: Some(s.redo.len()), failed_features, warned, model, ..entry_point(s, worked) };
        if let Some(first) = continuing {
            entry.name_marks = first.name_marks.clone();
        }
        s.sketch_entry = Some(entry);
        if restore_marker.is_some()
            && let Some(index) = s.doc.feature_index(id)
        {
            let marker = (index + 1 < s.doc.features.len()).then_some(index + 1);
            if s.doc.marker != marker {
                s.doc_mut().marker = marker;
            }
            s.selection.clear();
        }
    }
    s.active_sketch = Some(id);
    if !s.selection.is_empty() {
        let mut selection = Vec::with_capacity(s.selection.len());
        for item in std::mem::take(&mut s.selection) {
            let item = item.in_edited_sketch(s);
            if !selection.contains(&item) {
                selection.push(item);
            }
        }
        s.selection = selection;
    }
    s.sketching_view = Some(sketching_view);
    s.revision += 1;
    Ok(json!({"sketch": id, "sketching_view": sketching_view, "name": name}))
}

/// The design and undo history as they are now, where a sketch is entered (its id set after).
fn entry_point(s: &Session, working_features: std::collections::BTreeSet<u64>) -> SketchEntry {
    SketchEntry {
        sketch: 0,
        doc: s.doc.clone(),
        working_features: std::sync::Arc::new(working_features),
        failed_features: std::sync::Arc::default(),
        name_marks: std::sync::Arc::new(s.name_marks()),
        warned: None,
        undo_len: s.undo.len(),
        undo_top: s.undo.last().map(|snap| snap.doc.clone()),
        edit_redo_len: None,
        restore_marker: None,
        model: None,
        pending_moves: s.pending_moves.clone(),
        exploded: s.exploded.clone(),
        exploded_view: s.exploded_view,
        pending_move_records: s.pending_move_records.clone(),
        pending_joint_bases: s.pending_joint_bases.clone(),
        last_capture_state: s.last_capture_state.clone(),
        visibility: s.visibility.clone(),
        bodies_hidden_together: s.bodies_hidden_together.clone(),
    }
}

fn restore_on_exit(cmd: &str, p: &Value) -> Result<bool> {
    match p.get("restore_marker") {
        None => Ok(true),
        Some(Value::Bool(restore)) => Ok(*restore),
        _ => Err(bad(cmd, "`restore_marker` must be a boolean")),
    }
}

/// Cancel Sketch (#3838): the design as it was when the open sketch was entered. The entry is
/// used only while the undo history still runs through it: the same steps before it, and every
/// step since taken in this sketch. Otherwise the steps since can't be told apart from others,
/// and Finish Sketch is the way out.
fn cancel_sketch(s: &mut Session, p: &Value) -> Result<Value> {
    if s.sheet_sketching() {
        return super::drawing_sketch::cancel(s, p);
    }
    let cmd = "sketch.cancel";
    let restore = restore_on_exit(cmd, p)?;
    let id = sketch_store::active(s).ok_or_else(|| bad(cmd, "no sketch is being edited"))?;
    let entry = s.sketch_entry.clone().filter(|entry| entry.sketch == id);
    let current = entry.filter(|entry| {
        // The step that was newest when the sketch was opened is at its place, or below it: the
        // undo limit drops the oldest steps, which moves the rest down (#28318). When the limit
        // has dropped that step too, a full history made only of this sketch's steps still leads
        // back. A shorter one without that step is not this entry's: a worker's begins empty.
        let before = s.undo.get(..entry.undo_len.min(s.undo.len())).unwrap_or_default();
        let start = match &entry.undo_top {
            Some(top) => match before.iter().rposition(|snap| std::sync::Arc::ptr_eq(&snap.doc, top)) {
                Some(i) => Some(i + 1),
                None => (s.undo.len() >= crate::MAX_UNDO).then_some(0),
            },
            None => (entry.undo_len == 0).then_some(0),
        };
        let same_before = start.is_some();
        // The step that created the sketch was taken before it was open: its state is the entry's.
        let since = start.and_then(|start| s.undo.get(start..)).unwrap_or_default();
        // Drawing commands can run while this model sketch remains active. Restoring
        // the whole entry design would discard their work. Immutable drawing Arcs
        // prove both membership and contents stayed unchanged, without walking their
        // payloads. Check the retained suffix too: drawing membership can change
        // and later return to its entry state. A drawing step undone out of this
        // suffix can stay in redo: the normal model commit preserves foreign redo.
        let same_drawings = |doc: &solidcraft_doc::Document| {
            doc.drawings.len() == entry.doc.drawings.len() && doc.drawings.iter().zip(&entry.doc.drawings).all(|(a, b)| std::sync::Arc::ptr_eq(a, b))
        };
        // After a cancel or an undo the design's id counter is behind the ids given out, and
        // Create Sketch raises it before the entry is taken: that step then holds the entry's
        // design with the older counter (#30199). In an older design Create Sketch also marks the
        // features whose bodies are named by pick or by face from then on (#42077, #46046).
        let entry_state = |doc: &std::sync::Arc<solidcraft_doc::Document>| {
            std::sync::Arc::ptr_eq(doc, &entry.doc)
                || (doc.next_id <= entry.doc.next_id && {
                    let mut raised = (**doc).clone();
                    raised.next_id = entry.doc.next_id;
                    for f in &mut raised.features {
                        let Some(marked) = entry.doc.feature(f.id) else { continue };
                        f.names_by_pick |= marked.names_by_pick;
                        if f.pieces_by_face.is_empty() {
                            f.pieces_by_face.clone_from(&marked.pieces_by_face);
                        }
                    }
                    raised == *entry.doc
                })
        };
        same_before
            && same_drawings(&s.doc)
            && since.iter().all(|snap| snap.part.is_none() && same_drawings(&snap.doc))
            && since.iter().enumerate().all(|(i, snap)| snap.active_sketch == Some(id) || (i == 0 && entry_state(&snap.doc)))
    });
    let Some(entry) = current else {
        let way_out = if goes_when_finished(s, id) {
            "use Finish Sketch to leave it, which removes the sketch because it is empty now"
        } else {
            "use Finish Sketch to leave it as it is now"
        };
        return Err(bad(cmd, format!("the undo history no longer leads back to where this sketch was opened: {way_out}")));
    };
    let created = entry.doc.feature(id).is_none();
    let marker = if restore { entry.restore_marker.unwrap_or(entry.doc.marker) } else { s.doc.marker };
    // As Undo does: the session evaluates the design it is given.
    // Undo of Cancel reopens this edit, so retain its return position for a later Finish.
    s.sketch_entry = entry.restore_marker.map(|_| entry.clone());
    s.doc = entry.doc;
    let marker = marker.filter(|m| *m < s.doc.features.len());
    if s.doc.marker != marker {
        s.doc_mut().marker = marker;
    }
    s.active_sketch = None;
    s.sketching_view = None;
    s.selection.clear();
    s.revision += 1;
    Ok(json!({"sketch": id, "removed": created}))
}

fn finish_sketch(s: &mut Session, p: &Value) -> Result<Value> {
    let restore = restore_on_exit("sketch.finish", p)?;
    if s.sheet_sketching() {
        return super::drawing_sketch::finish(s, p);
    }
    finish_model_edit(s, restore, true)
}

/// Whether Finish Sketch removes the sketch `id` instead of keeping it. Only a sketch a person
/// entered from the UI goes when nothing was drawn in it; one a script or an agent made stays, so
/// a command that creates it and edits it later still finds it.
fn goes_when_finished(s: &Session, id: u64) -> bool {
    s.sketch_by_person == Some(id) && sketch_store::read(&s.doc, id).is_ok_and(crate::edit_start::empty_geometry)
}

/// Put the history marker back where it was before Edit Sketch rolled the timeline back to its sketch.
pub(crate) fn restore_history_marker(s: &mut Session, marker: Option<usize>) {
    let marker = marker.filter(|m| *m < s.doc.features.len());
    if s.doc.marker != marker {
        s.doc_mut().marker = marker;
    }
}

/// Finish the model receiver even when another window has a drawing open. `fold` groups the
/// sketch's own steps into one undo step, as Finish Sketch does. Another edit that finishes
/// the sketch leaves them apart (#15414): one Undo then takes back one change of the sketch,
/// not the whole session the person had drawn.
pub(crate) fn finish_model_edit(s: &mut Session, restore: bool, fold: bool) -> Result<Value> {
    // Leaving the sketch closes the group open in it, in the edit's last step.
    super::sketch_group::close_on_leaving_checked(s, "sketch.finish")?;
    let id = s.active_sketch.take();
    s.sketching_view = None;
    let profiles = id.and_then(|i| s.model.state().sketch(i).map(|ss| ss.profiles.len())).unwrap_or(0);
    if let Some(entry) = s.sketch_entry.take().filter(|entry| Some(entry.sketch) == id)
        && let Some(marker) = entry.restore_marker
    {
        if fold {
            finish_edit_history(s, &entry, marker);
        } else {
            keep_edit_history(s, &entry, marker);
        }
        if restore {
            let marker = marker_in(marker, &entry.doc, &s.doc);
            restore_history_marker(s, marker);
        }
        s.selection.clear();
    } else if let Some(sketch) = id {
        qualify_selected_sketch_points(s, sketch);
    }
    let goes = id.filter(|id| goes_when_finished(s, *id));
    s.sketch_by_person = None;
    if let Some(id) = goes {
        s.doc_mut().delete_feature(id)?;
    }
    s.revision += 1;
    Ok(json!({"sketch": id, "profiles": profiles}))
}

/// Bare `SketchPoint` selections that belong to the sketch just finished keep their sketch id
/// (`<sketch>:<point>`) when the edit ends without clearing the selection, so later reads
/// (`selection.get`, Measure) still resolve to this sketch rather than a later sketch with the
/// same point id (#32101).
pub(crate) fn qualify_selected_sketch_points(s: &mut Session, sketch: u64) {
    if !s.selection.iter().any(|item| matches!(item, Sel::SketchPoint { id } if Sel::point_sketch(id).is_none())) {
        return;
    }
    let Ok(sk) = sketch_store::read(&s.doc, sketch) else { return };
    let mut out = Vec::with_capacity(s.selection.len());
    for mut item in std::mem::take(&mut s.selection) {
        if let Sel::SketchPoint { id } = &mut item
            && Sel::point_sketch(id).is_none()
            && sk.point_index(id).is_some()
        {
            *id = format!("{sketch}:{id}");
        }
        if !out.contains(&item) {
            out.push(item);
        }
    }
    s.selection = out;
}

/// Where the steps of this sketch's edit begin in the history: the step after the one that held
/// the design as it was when the sketch was opened. The anchor may have moved when the undo
/// limit trimmed older steps; if it is gone, only a stack entirely from this sketch counts.
fn edit_history_start(s: &Session, entry: &SketchEntry) -> Option<usize> {
    use std::sync::Arc;
    match &entry.undo_top {
        Some(top) => s.undo.iter().rposition(|snap| Arc::ptr_eq(&snap.doc, top)).map(|i| i + 1),
        None => Some(0),
    }
    .or_else(|| (s.undo.len() == crate::MAX_UNDO && s.undo.iter().all(|snap| snap.active_sketch == Some(entry.sketch))).then_some(0))
    .filter(|&start| s.undo.get(start..).is_some_and(|steps| steps.iter().all(|snap| snap.active_sketch == Some(entry.sketch))))
}

/// Another edit finished the sketch (#15414): the steps of its edit stay in the history, one
/// change each, and each of them describes the complete design, with the temporary rollback
/// undone with it. One Undo then takes back one change of the sketch, not the whole session.
fn keep_edit_history(s: &mut Session, entry: &SketchEntry, marker: Option<usize>) {
    let Some(start) = edit_history_start(s, entry) else { return };
    // Each snapshot stands alone. Skip just the intermediate edits that cannot be closed.
    s.undo.extract_if(start.., |step| !complete_edit_step(step, entry, marker)).for_each(drop);
    complete_redo_steps(&mut s.redo, entry, marker);
}

/// The place `marker` in the timeline of the design `entered` for an edit, in `now`: a Break or Trim adds a
/// Rotate step for a new piece of a frame member right after the member's own (#42978).
fn marker_in(marker: Option<usize>, entered: &solidcraft_doc::Document, now: &solidcraft_doc::Document) -> Option<usize> {
    let mut marker = marker?;
    if now.features.len() != entered.features.len() {
        let known: std::collections::HashSet<u64> = entered.features.iter().map(|f| f.id).collect();
        for (at, _) in now.features.iter().enumerate().filter(|(_, f)| !known.contains(&f.id)) {
            if at <= marker {
                marker = marker.saturating_add(1);
            }
        }
    }
    Some(marker)
}

/// Normalize retained redo snapshots from a finished sketch edit, dropping any model redo step
/// (and further-future model redo steps built on it) whose open patterned seed cannot close
/// cleanly so Redo can never restore a detached pattern copy.
fn complete_redo_steps(redo: &mut Vec<crate::Snapshot>, entry: &SketchEntry, marker: Option<usize>) {
    let mut poisoned_model = false;
    let mut keep = vec![true; redo.len()];
    for (step, retain) in redo.iter_mut().zip(&mut keep).rev() {
        if poisoned_model && step.part.is_none() {
            *retain = false;
        } else if step.active_sketch == Some(entry.sketch) && !complete_edit_step(step, entry, marker) {
            *retain = false;
            poisoned_model = true;
        }
    }
    let mut idx = 0;
    redo.retain(|_| {
        let ok = keep[idx];
        idx += 1;
        ok
    });
}

/// A step of a finished sketch's edit describes the whole design: the temporary rollback the
/// edit used is undone with it, and the sketch is closed, as another edit left it.
fn complete_edit_step(step: &mut crate::Snapshot, entry: &SketchEntry, marker: Option<usize>) -> bool {
    use std::sync::Arc;
    let doc = Arc::make_mut(&mut step.doc);
    doc.marker = marker_in(marker, &entry.doc, doc).filter(|m| *m < doc.features.len());
    // A drawing step restores only its drawing, never this model sketch.
    if step.part.is_none() && !super::sketch_group::try_close_open_groups(doc) {
        return false;
    }
    step.active_sketch = None;
    step.sketching_view = None;
    step.sketch_restore_marker = None;
    step.sketch_entry = None;
    true
}

/// Fold only the steps still belonging to this edit. Its snapshots describe the complete
/// design, never the temporary marker. The anchor may have moved when the undo limit trimmed
/// older steps; if it is gone, only a stack entirely from this sketch can be folded safely.
fn finish_edit_history(s: &mut Session, entry: &SketchEntry, marker: Option<usize>) {
    use std::sync::Arc;
    let Some(start) = edit_history_start(s, entry) else {
        return;
    };
    let mut before = (*entry.doc).clone();
    before.marker = marker.filter(|m| *m < before.features.len());
    let mut after = (*s.doc).clone();
    after.marker = marker_in(marker, &entry.doc, &after).filter(|m| *m < after.features.len());
    let section = s.undo.get(start..).unwrap_or_default().iter().find_map(|snap| snap.section.clone()).filter(|was| *was != s.section_state());
    let changed = before != after
        || entry.pending_moves != s.pending_moves
        || entry.pending_move_records != s.pending_move_records
        || entry.visibility != s.visibility
        || section.is_some();
    let folded_steps = s.undo.get(start..).unwrap_or_default().iter().map(|snap| snap.steps).sum::<usize>().max(1);
    s.undo.truncate(start);
    if changed {
        s.undo.push(Snapshot {
            id: crate::StepId::next(),
            label: "Edit Sketch".into(),
            steps: folded_steps,
            plugin_owner: None,
            doc: Arc::new(before),
            active_sketch: None,
            sketching_view: None,
            sketch_restore_marker: None,
            sketch_entry: None,
            active_sheet_sketch: s.active_sheet_sketch.clone(),
            pending_moves: entry.pending_moves.clone(),
            exploded: entry.exploded.clone(),
            exploded_view: entry.exploded_view,
            pending_move_records: entry.pending_move_records.clone(),
            pending_joint_bases: entry.pending_joint_bases.clone(),
            last_capture_state: entry.last_capture_state.clone(),
            visibility: entry.visibility.clone(),
            bodies_hidden_together: entry.bodies_hidden_together.clone(),
            part: None,
            numbers: Vec::new(),
            section,
            active_switch: None,
            evaluated: None,
        });
        s.trim_undo_history();
    }
    // Redo of a step undone while editing must not reopen a finished temporary rollback or
    // normalize an unclosable open patterned seed into a detached pattern.
    complete_redo_steps(&mut s.redo, entry, marker);
}

// ---------------------------------------------------------------------------------------------
// Drawing

/// The id a drawing command gives its geometry, checked against the names that geometry
/// will carry: a curve's id goes into the name of the faces the curve makes
/// (`F2:side:<id>`), and a name reads some characters as its own. An id holding one of
/// them would split every name it lands in, so it is refused here (#5858). So is an id a design
/// file cannot keep ([`crate::schema::sketch_shapes::id_problem`], which says both).
fn named_id(cmd: &str, id: Option<&str>) -> Result<Option<String>> {
    match id {
        Some(i) => match crate::schema::sketch_shapes::id_problem(i) {
            Some(why) => Err(bad(cmd, why)),
            None => Ok(Some(i.to_string())),
        },
        None => Ok(None),
    }
}

fn draw_line(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.line";
    let paper = s.sheet_sketching();
    // The shared preprocessor refuses model snaps before a sheet tool reads them.
    let p = &super::sketch_project::snap_points(s, p, cmd)?;
    let list = p.get("points").and_then(Value::as_array).cloned().ok_or_else(|| bad(cmd, "`points` must be a list"))?;
    if let Some(why) = crate::schema::sketch_shapes::line_points_refusal(list.len()) {
        return Err(bad(cmd, why));
    }
    let closed = bool_(p, "closed").unwrap_or(false);
    let infer = bool_(p, "infer").unwrap_or(false);
    let ids = string_list(cmd, p, "ids")?;
    for id in &ids {
        named_id(cmd, Some(id))?;
    }
    let ((curves, cons), info) = draw(s, p, cmd, |sk, doc| {
        let args: Vec<PArg> = list.iter().map(|v| parg_in(sk, doc, v, cmd, paper)).collect::<Result<_>>()?;
        let n = args.len();
        let segs = if closed { n } else { n - 1 };
        let mut pts: Vec<Option<usize>> = args.iter().map(PArg::idx).collect();
        let mut curves = Vec::new();
        let mut cons = Vec::new();
        let mut lines = if infer || segs < 2 { LineSink::OneByOne(&mut *sk) } else { LineSink::Batch(sk.batch()) };
        for i in 0..segs {
            let j = (i + 1) % n;
            let (Some(a), Some(b)) = (args.get(i), args.get(j)) else { continue };
            // Ends closer than this would both be connected to one point (#11001).
            if a.pos().dist(b.pos()) < CONNECT_TOL {
                return Err(bad(cmd, "zero-length line"));
            }
            let id = ids.get(i).map(String::as_str);
            let c = lines.add_line(a.pos(), b.pos(), pts.get(i).copied().flatten(), pts.get(j).copied().flatten(), id)?;
            if let Some(CurveKind::Line { a: pa, b: pb }) = lines.sketch().curves.get(c).map(|c| c.kind.clone()) {
                if let Some(slot) = pts.get_mut(i) {
                    *slot = Some(pa);
                }
                if let Some(slot) = pts.get_mut(j) {
                    *slot = Some(pb);
                }
            }
            if infer && let LineSink::OneByOne(sk) = &mut lines {
                let d = b.pos() - a.pos();
                let axis = if d.y.abs() <= d.len() * 1e-9 {
                    cons.push(add_c(sk, ConstraintKind::Horizontal { l: c })?);
                    true
                } else if d.x.abs() <= d.len() * 1e-9 {
                    cons.push(add_c(sk, ConstraintKind::Vertical { l: c })?);
                    true
                } else {
                    false
                };
                if let Some(k) = infer_at_start(sk, c, axis) {
                    cons.push(add_c(sk, k)?);
                }
            }
            curves.push(c);
        }
        mark_construction(sk, &curves, p);
        Ok((ids_of(sk, &curves), cons))
    })?;
    draw_reply((curves, cons), info)
}

/// Where `sketch.line` adds its segments. Without `infer` a batch indexes the sketch's ids once,
/// so each segment's ids cost a lookup instead of several searches of the whole sketch (#28864),
/// with the same ids, reused points and errors as [`Sketch::add_line`]. `infer` adds constraints
/// between segments, which the batch's index would miss, so it adds them one by one as before,
/// as does a single segment, which an index would not save a search.
enum LineSink<'a> {
    OneByOne(&'a mut Sketch),
    Batch(solidcraft_sketch::SketchBatch<'a>),
}

impl LineSink<'_> {
    fn add_line(&mut self, p0: Vec2, p1: Vec2, a: Option<usize>, b: Option<usize>, id: Option<&str>) -> Result<usize> {
        Ok(match self {
            Self::OneByOne(sk) => sk.add_line(p0, p1, a, b, id)?,
            Self::Batch(batch) => batch.add_line(p0, p1, a, b, id)?,
        })
    }

    fn sketch(&self) -> &Sketch {
        match self {
            Self::OneByOne(sk) => sk,
            Self::Batch(batch) => batch.sketch(),
        }
    }
}

/// A relation the new line `c` has with the curve it starts from (drawn exactly so): tangent
/// to an arc, or perpendicular to a line (parallel continuations are left alone). `axis`: the
/// line already got horizontal/vertical, so a perpendicular to an axis-aligned line would be
/// redundant.
fn infer_at_start(sk: &Sketch, c: usize, axis: bool) -> Option<ConstraintKind> {
    let CurveKind::Line { a, b } = sk.curves.get(c)?.kind else { return None };
    let (pa, pb) = (sk.point(a)?, sk.point(b)?);
    let u = (pb - pa).normalized()?;
    for (i, o) in sk.curves.iter().enumerate() {
        if i == c || !o.kind.uses(a) {
            continue;
        }
        match o.kind {
            CurveKind::Arc { c: cc, .. } => {
                let r = (pa - sk.point(cc)?).normalized()?;
                if r.dot(u).abs() < 1e-9 {
                    return Some(ConstraintKind::Tangent { a: i, b: c });
                }
            }
            CurveKind::Line { a: oa, b: ob } => {
                let v = (sk.point(ob)? - sk.point(oa)?).normalized()?;
                let o_axis = v.x.abs() < 1e-9 || v.y.abs() < 1e-9;
                if u.dot(v).abs() < 1e-9 && !(axis && o_axis) {
                    return Some(ConstraintKind::Perpendicular { a: i, b: c });
                }
            }
            _ => {}
        }
    }
    None
}

/// Closed polygon of lines through new or referenced corner points.
fn polygon_lines(sk: &mut Sketch, corners: &[Vec2]) -> Result<(Vec<usize>, Vec<usize>)> {
    let corners: Vec<(Vec2, Option<usize>)> = corners.iter().map(|c| (*c, None)).collect();
    polygon_lines_on(sk, &corners)
}

/// [`polygon_lines`] where a corner may be a point the sketch already has, rather than a new one.
fn polygon_lines_on(sk: &mut Sketch, corners: &[(Vec2, Option<usize>)]) -> Result<(Vec<usize>, Vec<usize>)> {
    let mut pts = Vec::with_capacity(corners.len());
    for (at, own) in corners {
        pts.push(match own {
            Some(i) => *i,
            None => sk.add_point(*at, None)?,
        });
    }
    let n = pts.len();
    let mut lines = Vec::new();
    for i in 0..n {
        let (Some(a), Some(b)) = (pts.get(i), pts.get((i + 1) % n)) else { continue };
        lines.push(sk.add_line_pts(*a, *b, None)?);
    }
    Ok((lines, pts))
}

fn rectangle_equal(p: &Value, cmd: &str) -> Result<bool> {
    match p.get("equal") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(equal)) => Ok(*equal),
        _ => Err(bad(cmd, "`equal` must be true or false")),
    }
}

fn square_corner(a: Vec2, b: Vec2, centered: bool, cmd: &str) -> Result<Vec2> {
    crate::kernel::affine::rectangle_corner([a.x, a.y], [b.x, b.y], centered, true, None, None)
        .map(|p| Vec2::new(p[0], p[1]))
        .ok_or_else(|| bad(cmd, "the square's corners must be finite and distinct"))
}

/// The constraints that keep the sides `l` (bottom, right, top, left) a rectangle: each side
/// horizontal or vertical, or with `rotatable` the sides parallel and perpendicular and only the
/// bottom horizontal (#21467), so deleting that one constraint lets the rectangle turn. Both hold
/// the same freedom. `equal` keeps adjacent sides equal in either orientation mode.
fn rect_constraints(sk: &mut Sketch, l: &[usize], rotatable: bool, equal: bool) -> Result<Vec<String>> {
    let mut cons = Vec::new();
    if let [a, b, c, d] = l[..]
        && rotatable
    {
        cons.push(add_c(sk, ConstraintKind::Horizontal { l: a })?);
        cons.push(add_c(sk, ConstraintKind::Perpendicular { a, b })?);
        cons.push(add_c(sk, ConstraintKind::Parallel { a, b: c })?);
        cons.push(add_c(sk, ConstraintKind::Parallel { a: b, b: d })?);
    } else if let [a, b, c, d] = l[..] {
        cons.push(add_c(sk, ConstraintKind::Horizontal { l: a })?);
        cons.push(add_c(sk, ConstraintKind::Horizontal { l: c })?);
        cons.push(add_c(sk, ConstraintKind::Vertical { l: b })?);
        cons.push(add_c(sk, ConstraintKind::Vertical { l: d })?);
    }
    if equal && let [a, b, _, _] = l[..] {
        cons.push(add_c(sk, ConstraintKind::Equal { a, b })?);
    }
    Ok(cons)
}

/// Canonical point indices for shared and transitively coincident sketch endpoints.
/// Kept inside the engine for command connectivity and implied-axis checks.
pub(super) fn coincident_points(sk: &Sketch) -> Vec<usize> {
    let mut parent: Vec<usize> = (0..sk.points.len()).collect();
    let root = |parent: &mut [usize], mut i: usize| {
        for _ in 0..parent.len() {
            match parent.get(i) {
                Some(&up) if up != i => {
                    let grandparent = parent.get(up).copied().unwrap_or(up);
                    if let Some(slot) = parent.get_mut(i) {
                        *slot = grandparent;
                    }
                    i = up;
                }
                _ => break,
            }
        }
        i
    };
    for c in &sk.constraints {
        if let ConstraintKind::Coincident { p, q } = c.kind {
            let (rp, rq) = (root(&mut parent, p), root(&mut parent, q));
            if rp != rq
                && let Some(slot) = parent.get_mut(rp)
            {
                *slot = rq;
            }
        }
    }
    (0..parent.len()).map(|i| root(&mut parent, i)).collect()
}

/// Whether line `l` being horizontal (`horizontal`) or vertical already follows from another
/// constraint than `own`: its ends coincide with the ends of a line constrained the same way (a
/// side two rectangles share), or with two points constrained level (or plumb).
fn axis_implied(sk: &Sketch, l: usize, horizontal: bool, own: &str) -> bool {
    let Some(CurveKind::Line { a, b }) = sk.curves.get(l).map(|c| &c.kind) else { return false };
    let (a, b) = (*a, *b);
    let groups = coincident_points(sk);
    let root = |i: usize| groups.get(i).copied().unwrap_or(i);
    let (ra, rb) = (root(a), root(b));
    sk.constraints.iter().filter(|c| c.id != own).any(|c| {
        let ends = match (&c.kind, horizontal) {
            (ConstraintKind::Horizontal { l: m }, true) | (ConstraintKind::Vertical { l: m }, false) if *m != l => {
                match sk.curves.get(*m).map(|c| &c.kind) {
                    Some(CurveKind::Line { a, b }) => Some((*a, *b)),
                    _ => None,
                }
            }
            (ConstraintKind::HorizontalPoints { p, q }, true) | (ConstraintKind::VerticalPoints { p, q }, false) => Some((*p, *q)),
            _ => None,
        };
        ends.is_some_and(|(p, q)| {
            let (rp, rq) = (root(p), root(q));
            rp != rq && ((rp, rq) == (ra, rb) || (rp, rq) == (rb, ra))
        })
    })
}

/// Drawing adds horizontal/vertical only where it is not already implied: a rectangle drawn
/// onto another's side shares that side's direction through the two coincident corners, so a
/// second "vertical" there would only be redundant. Drops such constraints among `cons` (the
/// drawing's own) from the sketch and the list.
fn drop_implied_axes(sk: &mut Sketch, cons: &mut Vec<String>) {
    let mut dropped = Vec::new();
    for id in cons.iter() {
        let axis = sk.constraints.iter().find(|c| &c.id == id).and_then(|c| match c.kind {
            ConstraintKind::Horizontal { l } => Some((l, true)),
            ConstraintKind::Vertical { l } => Some((l, false)),
            _ => None,
        });
        if let Some((l, horizontal)) = axis
            && axis_implied(sk, l, horizontal, id)
        {
            sk.constraints.retain(|c| &c.id != id);
            dropped.push(id.clone());
        }
    }
    cons.retain(|id| !dropped.contains(id));
}

/// Which side and corner of an axis-aligned rectangle is which, from its lines and corner
/// points as `polygon_lines` made them (counter-clockwise from the bottom-left corner), so a
/// caller can dimension it without inspecting the sketch first.
fn rect_names(sk: &Sketch, l: &[usize], pts: &[usize]) -> (RectSides, RectCorners) {
    let curve = |i: usize| l.get(i).and_then(|c| sk.curves.get(*c)).map(|c| c.id.clone());
    let point = |i: usize| pts.get(i).and_then(|q| sk.points.get(*q)).map(|q| q.id.clone());
    (
        RectSides { bottom: curve(0), right: curve(1), top: curve(2), left: curve(3) },
        RectCorners { bottom_left: point(0), bottom_right: point(1), top_right: point(2), top_left: point(3) },
    )
}

/// The reply of a rectangle with named sides and corners, built from [`RectResult`].
fn rect_result(sk_out: (Vec<String>, Vec<String>), (sides, corners): (RectSides, RectCorners), info: Value) -> Result<Value> {
    let reply = RectResult { curves: sk_out.0, constraints: sk_out.1, sketch: info, sides, corners, created: None, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// A rectangle corner (or an ellipse's centre and major end): `[x, y]` of numbers, or with a
/// coordinate typed as an expression (as a `sketch.line` point is): where it is now and the
/// expressions that place it.
pub(super) fn corner_arg(doc: &solidcraft_doc::Document, sk: &Sketch, p: &Value, k: &str, cmd: &str, paper: bool) -> Result<(Vec2, PointExprs)> {
    let v = p.get(k).ok_or_else(|| bad(cmd, format!("`{k}` must be a point [x, y] of numbers (each below 1e9 in size)")))?;
    match expr_point_in(doc, sk, v, cmd, paper)? {
        Some((at, exprs)) => Ok((at, exprs.unwrap_or_default())),
        None => Ok((req_vec2(cmd, p, k)?, PointExprs::default())),
    }
}

/// How the text form of a snap begins: a midpoint, a point on a curve, a crossing of two curves, a
/// model vertex, or another sketch's point or line midpoint. Read by `is_snap`, the rectangle
/// corners' schema pattern and the rectangle tools' `held`; `snap_points` and the other drawing
/// tools still keep their own copies.
pub const SNAP_PREFIXES: [&str; 5] = ["mid:", "on:", "x:", "vertex:", "sketch:"];

/// Whether a point argument is a snap `sketch_project::snap_points` turns into a point: a click
/// snapped while drawing (`"mid:<line>"`, `"on:<curve>:x,y"`, `"x:<a>+<b>:x,y"`, `"vertex:x,y,z"`)
/// or a model vertex or edge.
pub(crate) fn is_snap(v: &Value) -> bool {
    v.as_str().is_some_and(|t| SNAP_PREFIXES.iter().any(|k| t.starts_with(k))) || v.get("vertex").is_some() || v.get("on_edge").is_some()
}

/// A corner or the centre of a rectangle: where it is, the expressions that place it, and the
/// point a snap made for it.
struct Corner {
    at: Vec2,
    exprs: PointExprs,
    snap: Option<usize>,
}

/// The corner `k` of a rectangle: [`corner_arg`], or a snap, as a `sketch.line` point takes one.
/// `given` is the command's parameters and `p` the same after `sketch_project::snap_points`, where
/// a snap has become the id of the point it made: on its curve, at its midpoint or crossing, or
/// the projection of its model vertex. `sk` is the sketch as `snap_points` left it, so an
/// expression over another point reads that sketch too. A snap that made no point of the sketch
/// is refused, as `sketch.point` refuses it.
fn corner_or_snap(s: &Session, sk: &Sketch, given: &Value, p: &Value, k: &str, cmd: &str) -> Result<Corner> {
    let Some(snap) = given.get(k).filter(|v| is_snap(v)) else {
        let (at, exprs) = corner_arg(&s.doc, sk, p, k, cmd, s.sheet_sketching())?;
        return Ok(Corner { at, exprs, snap: None });
    };
    let made = str_(p, k).filter(|_| p.get(k) != Some(snap)).and_then(|id| {
        let i = sk.resolve_point(id)?;
        Some((i, sk.point(i)?))
    });
    let Some((i, at)) = made else { return Err(bad(cmd, format!("`{k}` {CORNER_MUST}"))) };
    Ok(Corner { at, exprs: PointExprs::default(), snap: Some(i) })
}

/// A snap is made in the sketch being edited (`sketch_project::snap_points`), so a snapped corner
/// among `keys` in a call whose `sketch` names another sketch is refused, before anything is made.
/// A drawing sheet's sketch takes no snap yet: `snap_points` refuses it there, in its own words.
fn snaps_in_edited_sketch(s: &Session, p: &Value, keys: &[&str], cmd: &str) -> Result<()> {
    let Some(k) = keys.iter().find(|k| p.get(**k).is_some_and(is_snap)) else { return Ok(()) };
    if s.sheet_sketching() {
        return Ok(());
    }
    if sketch_store::active(s) == Some(sketch_store::target(s, p, cmd)?) {
        return Ok(());
    }
    Err(bad(cmd, format!("`{k}` is a snap, which is taken only in the sketch being edited: edit that sketch first, or give `{k}` as [x, y]")))
}

/// The point a snapped corner is built on: the snap's own point, which the snap's constraints hold
/// (one on a curve or at a midpoint, two at a crossing, one per curve), so that deleting them
/// frees the corner. None for a corner that was not snapped, and for a snap to a model vertex: its point is
/// projected geometry the sketch cannot move, so the corner is a point of its own joined to it
/// ([`join_snapped`]), as a corner drawn onto an existing point is.
fn snap_point(sk: &Sketch, c: &Corner) -> Option<usize> {
    c.snap.filter(|i| sk.points.get(*i).is_some_and(|q| q.link.is_none()))
}

/// The constraints a snap made to hold its own point ([`snap_point`]), for the command's reply:
/// `sketch_project::snap_points` adds them before the rectangle is built. Read before the
/// rectangle adds constraints of its own to that point (a centre's midpoint on its diagonal).
fn snap_holds(sk: &Sketch, c: &Corner) -> Vec<String> {
    let Some(i) = snap_point(sk, c) else { return Vec::new() };
    let holds = |k: &ConstraintKind| matches!(k, ConstraintKind::PointOnCurve { p, .. } | ConstraintKind::Midpoint { p, .. } if *p == i);
    sk.constraints.iter().filter(|c| holds(&c.kind)).map(|c| c.id.clone()).collect()
}

/// Joins the built `corner` to the point `c` snapped to, when the corner is not that point itself
/// (see [`snap_point`]), and notes the corner in `joined` for [`connect_points_except`]. Not the
/// `connect` parameter's doing: a snap is kept with `connect: false` too, as a line's is.
fn join_snapped(sk: &mut Sketch, c: &Corner, corner: Option<&usize>, cons: &mut Vec<String>, joined: &mut Vec<usize>) -> Result<()> {
    if let (Some(i), Some(q)) = (c.snap, corner)
        && i != *q
    {
        cons.push(add_c(sk, ConstraintKind::Coincident { p: i, q: *q })?);
        joined.push(*q);
    }
    Ok(())
}

/// Holds sketch point `i` where `exprs` place it, when it has any (see [`add_placed_point`]).
pub(super) fn place_point(sk: &mut Sketch, i: Option<&usize>, exprs: PointExprs) {
    if exprs.x.is_none() && exprs.y.is_none() {
        return;
    }
    if let Some(q) = i.and_then(|i| sk.points.get_mut(*i)) {
        q.fixed = true;
        q.exprs = Some(Box::new(exprs));
    }
}

fn rect_two_point(s: &mut Session, given: &Value) -> Result<Value> {
    rect_two_point_with_equal(s, given, true)
}

/// Rounded rectangles need the square's initial placement before filleting, but add Equal to
/// the surviving straight sides afterwards, so the fillet need not rewrite that relation.
fn rect_two_point_with_equal(s: &mut Session, given: &Value, constrain_equal: bool) -> Result<Value> {
    let cmd = "sketch.rectangle.two_point";
    let equal = rectangle_equal(given, cmd)?;
    // A corner clicked on a curve, a midpoint, a crossing or a model vertex comes as that snap and
    // stays there, as a line's end does (#18756).
    snaps_in_edited_sketch(s, given, &["p0", "p1"], cmd)?;
    let p = &super::sketch_project::snap_points(s, given, cmd)?;
    // Read after the snaps have made their points: the sketch the rectangle is built in.
    let sk = sketch_store::read_for_command(s, p, cmd)?;
    let (c0, c1) = (corner_or_snap(s, &sk, given, p, "p0", cmd)?, corner_or_snap(s, &sk, given, p, "p1", cmd)?);
    let ((a, ea), (b, eb)) = ((c0.at, &c0.exprs), (c1.at, &c1.exprs));
    let b = if equal { square_corner(a, b, false, cmd)? } else { b };
    if (a.x - b.x).abs() < 1e-9 || (a.y - b.y).abs() < 1e-9 {
        return Err(bad(cmd, "the corners must differ in x and y"));
    }
    let (lo, hi) = (Vec2::new(a.x.min(b.x), a.y.min(b.y)), Vec2::new(a.x.max(b.x), a.y.max(b.y)));
    // Each side of the rectangle takes its coordinate from the corner it comes from.
    let (lo_x, hi_x) = if a.x <= b.x { (&ea.x, &eb.x) } else { (&eb.x, &ea.x) };
    let (lo_y, hi_y) = if a.y <= b.y { (&ea.y, &eb.y) } else { (&eb.y, &ea.y) };
    // Which of the four corners, counter-clockwise from the bottom-left, `p0` is; `p1` is opposite.
    let at0 = match (a.x <= b.x, a.y <= b.y) {
        (true, true) => 0,
        (false, true) => 1,
        (false, false) => 2,
        (true, false) => 3,
    };
    let at1 = (at0 + 2) % 4;
    let ((out, names), info) = edit(s, p, cmd, equal, |sk, _| {
        let first = sk.points.len();
        let mut corners = [(lo, None), (Vec2::new(hi.x, lo.y), None), (hi, None), (Vec2::new(lo.x, hi.y), None)];
        for (at, c) in [(at0, &c0), (at1, &c1)] {
            if let Some(corner) = corners.get_mut(at) {
                corner.1 = snap_point(sk, c);
            }
        }
        // The reply names the constraints holding a snapped corner too: they are the rectangle's.
        let mut cons: Vec<String> = [&c0, &c1].into_iter().flat_map(|c| snap_holds(sk, c)).collect();
        let (l, mut pts) = polygon_lines_on(sk, &corners)?;
        place_point(sk, pts.first(), PointExprs { x: lo_x.clone(), y: lo_y.clone() });
        place_point(sk, pts.get(2), PointExprs { x: hi_x.clone(), y: hi_y.clone() });
        cons.extend(rect_constraints(sk, &l, bool_(p, "rotatable").unwrap_or(false), equal && constrain_equal)?);
        let mut joined = Vec::new();
        join_snapped(sk, &c0, pts.get(at0), &mut cons, &mut joined)?;
        join_snapped(sk, &c1, pts.get(at1), &mut cons, &mut joined)?;
        mark_construction(sk, &l, p);
        cons.extend(connect_points_except(sk, first, p, &joined, &mut pts)?);
        drop_implied_axes(sk, &mut cons);
        Ok(((ids_of(sk, &l), cons), rect_names(sk, &l, &pts)))
    })?;
    rect_result(out, names, info)
}

/// A 2-point rectangle with its corners filleted, as one undo step: the rectangle and the
/// fillet run in a scratch session that replaces the design only when both succeed.
fn rect_rounded(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.rectangle.rounded";
    let equal = rectangle_equal(p, cmd)?;
    // The corners may be typed as expressions: `sketch.rectangle.two_point` below places them, so
    // here they are only worked out to check the radius against the sides.
    let sk = sketch_store::read_for_command(s, p, cmd)?;
    let ((a, _), (b, _)) = (corner_arg(&s.doc, &sk, p, "p0", cmd, s.sheet_sketching())?, corner_arg(&s.doc, &sk, p, "p1", cmd, s.sheet_sketching())?);
    let b = if equal { square_corner(a, b, false, cmd)? } else { b };
    let r_expr = req_expr(cmd, p, "radius")?;
    let r = drawn_value(&s.doc, &r_expr, Kind::Length, s.sheet_sketching()).map_err(|e| bad(cmd, format!("radius: {e}")))?;
    if !(r > 1e-9 && r < 1e8) {
        return Err(bad(cmd, "radius must be positive"));
    }
    let half = 0.5 * (a.x - b.x).abs().min((a.y - b.y).abs());
    if half > 1e-9 && r >= half - 1e-9 {
        let shown = super::sketch_modify::length_shown(&s.doc, half, || format!("{half:.3} mm"));
        return Err(bad(cmd, format!("the radius must be less than half the shorter side ({shown})")));
    }
    let mut rect = p.clone();
    if let Some(o) = rect.as_object_mut() {
        o.remove("radius");
    }
    let mut scratch = s.scratch();
    let out = if equal { rect_two_point_with_equal(&mut scratch, &rect, false)? } else { scratch.execute("sketch.rectangle.two_point", &rect)? };
    // The fillet rounds each corner by the two sides meeting there, not by the corner point: a
    // corner that lands on another curve's end is shared with it, and rounding the point would
    // weld the two together, leaving the corner on three curves (#7878).
    let sides: Vec<String> =
        ["bottom", "right", "top", "left"].iter().filter_map(|k| out["sides"].get(*k).and_then(Value::as_str).map(str::to_string)).collect();
    if sides.len() != 4 {
        return Err(bad(cmd, "the rectangle's sides are missing"));
    }
    let (bottom, right, top, left) = (&sides[0], &sides[1], &sides[2], &sides[3]);
    let mut fillet = json!({
        "points": [
            {"a": bottom, "b": left},
            {"a": bottom, "b": right},
            {"a": right, "b": top},
            {"a": top, "b": left},
        ],
        "radius": r_expr,
    });
    if let Some(sketch) = p.get("sketch") {
        fillet["sketch"] = sketch.clone();
    }
    let rounded = scratch.execute("sketch.fillet", &fillet)?;
    let arcs = rounded.get("curves").cloned().unwrap_or_else(|| json!([]));
    // Its centre (#7908): a point held at the midpoint of a construction diagonal between the
    // bottom-left and top-right arc centres, so it stays in the middle however the rectangle is
    // edited or dragged. Two coordinates, two equations: the centre adds no freedom.
    let corner = |k: usize| arcs.get(k).and_then(Value::as_str).map(str::to_string);
    let (bl, tr) = corner(0).zip(corner(2)).ok_or_else(|| bad(cmd, "the corner arcs are missing"))?;
    let ((diagonal, centre, centre_cons), info) = edit(&mut scratch, p, cmd, equal, |sk, _| {
        let mut cons = Vec::new();
        if equal {
            let a = sk.curve_index(bottom).ok_or_else(|| bad(cmd, "the rectangle lost its bottom side"))?;
            let b = sk.curve_index(right).ok_or_else(|| bad(cmd, "the rectangle lost its right side"))?;
            cons.push(add_c(sk, ConstraintKind::Equal { a, b })?);
        }
        let k0 = sk.curve_index(&bl).and_then(|a| arc_centre(sk, a));
        let k1 = sk.curve_index(&tr).and_then(|a| arc_centre(sk, a));
        let (k0, k1) = k0.zip(k1).ok_or_else(|| bad(cmd, "the corner arcs lost their centres"))?;
        let at = sk.point(k0).zip(sk.point(k1)).map(|(a, b)| (a + b) * 0.5).ok_or_else(|| bad(cmd, "the corner arcs lost their centres"))?;
        let diagonal = sk.add_line_pts(k0, k1, None)?;
        if let Some(c) = sk.curves.get_mut(diagonal) {
            c.construction = true;
        }
        let centre = sk.add_point(at, None)?;
        cons.push(add_c(sk, ConstraintKind::Midpoint { p: centre, l: diagonal })?);
        Ok((sk.curves.get(diagonal).map(|c| c.id.clone()), sk.points.get(centre).map(|q| q.id.clone()), cons))
    })?;
    // Session::execute records the wrapper's before snapshot. Nested history must not leak.
    scratch.undo.clear();
    s.accept_computed(scratch)?;
    let ids = |v: &Value, k: &str| -> Vec<String> {
        v.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
    };
    let side = |k: &str| out["sides"].get(k).and_then(Value::as_str).map(str::to_string);
    let arcs = ids(&rounded, "curves");
    // The sharp corners are gone (the lines end at the arcs now): the reply names no corners.
    let reply = RoundedRectResult {
        curves: ids(&out, "curves").into_iter().chain(arcs.iter().cloned()).collect(),
        constraints: ids(&out, "constraints").into_iter().chain(ids(&rounded, "constraints")).chain(centre_cons).collect(),
        sketch: if info.is_null() { rounded.get("sketch").or_else(|| out.get("sketch")).cloned().unwrap_or(Value::Null) } else { info },
        sides: RectSides { bottom: side("bottom"), right: side("right"), top: side("top"), left: side("left") },
        arcs,
        diagonal,
        centre,
        param: rounded.get("param").and_then(Value::as_str).map(str::to_string),
        expression: rounded.get("expression").and_then(Value::as_str).map(str::to_string),
        created: None,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

fn rect_center(s: &mut Session, given: &Value) -> Result<Value> {
    let cmd = "sketch.rectangle.center";
    let equal = rectangle_equal(given, cmd)?;
    // The centre and the corner take a snap as the 2-Point Rectangle's corners do (#18756).
    snaps_in_edited_sketch(s, given, &["center", "corner"], cmd)?;
    let p = &super::sketch_project::snap_points(s, given, cmd)?;
    // Read after the snaps have made their points, as the 2-Point Rectangle reads it.
    let sk = sketch_store::read_for_command(s, p, cmd)?;
    let (centre, corner) = (corner_or_snap(s, &sk, given, p, "center", cmd)?, corner_or_snap(s, &sk, given, p, "corner", cmd)?);
    let ((c, ec), (k, ek)) = ((centre.at, centre.exprs.clone()), (corner.at, corner.exprs.clone()));
    let k = if equal { square_corner(c, k, true, cmd)? } else { k };
    let h = Vec2::new((k.x - c.x).abs(), (k.y - c.y).abs());
    if h.x < 1e-9 || h.y < 1e-9 {
        return Err(bad(cmd, "the corner must differ from the centre in x and y"));
    }
    let ((out, names), info) = edit(s, p, cmd, equal, |sk, _| {
        let first = sk.points.len();
        // The corner given sits in the quadrant it was drawn in.
        let at = match (k.x >= c.x, k.y >= c.y) {
            (true, true) => 2,
            (false, true) => 3,
            (true, false) => 1,
            (false, false) => 0,
        };
        let mut corners = [(c - h, None), (Vec2::new(c.x + h.x, c.y - h.y), None), (c + h, None), (Vec2::new(c.x - h.x, c.y + h.y), None)];
        if let Some(q) = corners.get_mut(at) {
            q.1 = snap_point(sk, &corner);
        }
        let mut cons: Vec<String> = [&centre, &corner].into_iter().flat_map(|c| snap_holds(sk, c)).collect();
        let (l, mut pts) = polygon_lines_on(sk, &corners)?;
        place_point(sk, pts.get(at), ek);
        cons.extend(rect_constraints(sk, &l, bool_(p, "rotatable").unwrap_or(false), equal)?);
        let mut joined = Vec::new();
        join_snapped(sk, &corner, pts.get(at), &mut cons, &mut joined)?;
        // Both diagonals (construction), the centre at their crossing. Only the first carries
        // the midpoint constraint: diagonals of a parallelogram bisect each other, so a second
        // one would be redundant (over-constrained).
        if let (Some(p0), Some(p1), Some(p2), Some(p3)) = (pts.first(), pts.get(1), pts.get(2), pts.get(3)) {
            let diag = sk.add_line_pts(*p0, *p2, None)?;
            let diag2 = sk.add_line_pts(*p1, *p3, None)?;
            for d in [diag, diag2] {
                if let Some(cu) = sk.curves.get_mut(d) {
                    cu.construction = true;
                }
            }
            let cp = match snap_point(sk, &centre) {
                Some(i) => i,
                None => sk.add_point(c, None)?,
            };
            place_point(sk, Some(&cp), ec);
            cons.push(add_c(sk, ConstraintKind::Midpoint { p: cp, l: diag })?);
            join_snapped(sk, &centre, Some(&cp), &mut cons, &mut joined)?;
        }
        mark_construction(sk, &l, p);
        cons.extend(connect_points_except(sk, first, p, &joined, &mut pts)?);
        drop_implied_axes(sk, &mut cons);
        Ok(((ids_of(sk, &l), cons), rect_names(sk, &l, &pts)))
    })?;
    rect_result(out, names, info)
}

/// The direction of the anchored edge of an edge-centre rectangle: `direction`, else the
/// direction of `line`, else that of the line an `anchor` of the form `mid:<line>` snaps to.
/// Never a default axis: a rectangle with no orientation is an error.
fn edge_direction(sk: &Sketch, p: &Value, cmd: &str) -> Result<Vec2> {
    if let Some(v) = p.get("direction") {
        let d = direction2(v).ok_or_else(|| bad(cmd, "`direction` must be [dx, dy]"))?;
        return d.normalized().filter(|d| d.is_finite()).ok_or_else(|| bad(cmd, "`direction` must be a non-zero vector"));
    }
    let line = match (str_(p, "line"), p.get("mid_line").and_then(Value::as_str)) {
        (Some(l), _) | (None, Some(l)) => l,
        _ => {
            return Err(bad(
                cmd,
                "the edge's orientation is ambiguous: give `direction` [dx, dy] or `line` (a line it is parallel to), or anchor on a line's midpoint with \"mid:<line>\"",
            ));
        }
    };
    let c = sk.curve_index(line).ok_or_else(|| bad(cmd, format!("unknown sketch curve `{line}`")))?;
    let Some(solidcraft_sketch::Shape::Line { a, b }) = sk.shape(c) else { return Err(bad(cmd, format!("`{line}` is not a line"))) };
    (b - a).normalized().ok_or_else(|| bad(cmd, format!("`{line}` has no length")))
}

/// A rectangle from the midpoint of one edge (`anchor`) and a corner of the opposite edge (#4798).
/// The anchored edge runs along the given direction; the corner's offset along it is the
/// half-length and its offset across it the width, so the rectangle lies on the corner's side of
/// the anchor.
fn rect_edge_center(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.rectangle.edge_center";
    // A `mid:<line>` anchor becomes a point id when snapped; remember its line for the direction.
    let mut p = p.clone();
    if let Some(line) = p.get("anchor").and_then(Value::as_str).and_then(|a| a.strip_prefix("mid:")).map(str::to_string)
        && let Some(o) = p.as_object_mut()
    {
        o.insert("mid_line".into(), Value::String(line));
    }
    let p = &super::sketch_project::snap_points(s, &p, cmd)?;
    let k = req_vec2(cmd, p, "corner")?;
    let ((out, names), info) = edit(s, p, cmd, false, |sk, doc| {
        let first = sk.points.len();
        let anchor = req_parg(sk, doc, p, "anchor", cmd)?;
        let d = edge_direction(sk, p, cmd)?;
        let n = d.perp();
        let a = anchor.pos();
        let (w, h) = ((k - a).dot(n), (k - a).dot(d).abs());
        // Relative to the sketch's scale, so a tiny or huge rectangle is judged alike.
        let scale = a.len().max(k.len()).max(1.0);
        if !(w.is_finite() && h.is_finite()) || w.abs() < 1e-9 * scale || h < 1e-9 * scale {
            return Err(bad(cmd, "the corner must be off the anchored edge and off its perpendicular through the anchor"));
        }
        let (c0, c1) = (a - d * h, a + d * h);
        let (l, mut pts) = polygon_lines(sk, &[c0, c1, c1 + n * w, c0 + n * w])?;
        let mut cons = Vec::new();
        if let [l0, l1, l2, l3] = l[..] {
            let kinds = if d.y.abs() < 1e-12 {
                // Along the sketch's x axis: horizontal and vertical sides, as the other rectangles.
                [
                    ConstraintKind::Horizontal { l: l0 },
                    ConstraintKind::Horizontal { l: l2 },
                    ConstraintKind::Vertical { l: l1 },
                    ConstraintKind::Vertical { l: l3 },
                ]
                .to_vec()
            } else if d.x.abs() < 1e-12 {
                [
                    ConstraintKind::Vertical { l: l0 },
                    ConstraintKind::Vertical { l: l2 },
                    ConstraintKind::Horizontal { l: l1 },
                    ConstraintKind::Horizontal { l: l3 },
                ]
                .to_vec()
            } else {
                [ConstraintKind::Perpendicular { a: l0, b: l1 }, ConstraintKind::Parallel { a: l0, b: l2 }, ConstraintKind::Parallel { a: l1, b: l3 }]
                    .to_vec()
            };
            for k in kinds {
                cons.push(add_c(sk, k)?);
            }
            // The anchor stays at the middle of its edge.
            let ap = match anchor.idx() {
                Some(i) => i,
                None => sk.add_point(a, None)?,
            };
            cons.push(add_c(sk, ConstraintKind::Midpoint { p: ap, l: l0 })?);
        }
        mark_construction(sk, &l, p);
        cons.extend(connect_points_remapping(sk, first, p, &mut pts)?);
        drop_implied_axes(sk, &mut cons);
        let curve = |i: usize| l.get(i).and_then(|c| sk.curves.get(*c)).map(|c| c.id.clone());
        let point = |i: usize| pts.get(i).and_then(|q| sk.points.get(*q)).map(|q| q.id.clone());
        let names = (
            EdgeCenterRectSides { anchor: curve(0), side_a: curve(1), far: curve(2), side_b: curve(3) },
            EdgeCenterRectCorners { anchor_start: point(0), anchor_end: point(1), far_end: point(2), far_start: point(3) },
        );
        Ok(((ids_of(sk, &l), cons), names))
    })?;
    let ((curves, constraints), (sides, corners)) = (out, names);
    let reply = EdgeCenterRectResult { curves, constraints, sketch: info, sides, corners, created: None, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

fn rect_three_point(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.rectangle.three_point";
    let equal = rectangle_equal(p, cmd)?;
    let (a, b, c) = (req_vec2(cmd, p, "p0")?, req_vec2(cmd, p, "p1")?, req_vec2(cmd, p, "p2")?);
    let (a, b, c) = ([a.x, a.y], [b.x, b.y], [c.x, c.y]);
    let (length, height) = crate::kernel::affine::rectangle_three_point_dimensions(a, b, c).ok_or_else(|| bad(cmd, "p0 and p1 must differ"))?;
    if length <= solidcraft_geom::EPS {
        return Err(bad(cmd, "p0 and p1 must differ"));
    }
    if !equal && height.abs() < 1e-9 {
        return Err(bad(cmd, "p2 must not be on the first edge"));
    }
    let corners = crate::kernel::affine::rectangle_three_point(a, b, c, equal)
        .ok_or_else(|| bad(cmd, "the rectangle's corners must be finite and distinct"))?
        .map(|p| Vec2::new(p[0], p[1]));
    let (out, info) = edit(s, p, cmd, equal, |sk, _| {
        let first = sk.points.len();
        let (l, _) = polygon_lines(sk, &corners)?;
        let mut cons = Vec::new();
        if let [l0, l1, l2, l3] = l[..] {
            cons.push(add_c(sk, ConstraintKind::Perpendicular { a: l0, b: l1 })?);
            cons.push(add_c(sk, ConstraintKind::Parallel { a: l0, b: l2 })?);
            cons.push(add_c(sk, ConstraintKind::Parallel { a: l1, b: l3 })?);
            if equal {
                cons.push(add_c(sk, ConstraintKind::Equal { a: l0, b: l1 })?);
            }
        }
        mark_construction(sk, &l, p);
        cons.extend(connect_points(sk, first, p)?);
        drop_implied_axes(sk, &mut cons);
        Ok((ids_of(sk, &l), cons))
    })?;
    draw_reply(out, info)
}

/// Whether a radius and a diameter given for one circle name the same size, to 1e-4 of it (the
/// sketch's own point tolerance scaled by the size), so a diameter rounded to four or five
/// figures still agrees.
fn radius_and_diameter_agree(radius: f64, diameter: f64) -> bool {
    (2.0 * radius - diameter).abs() <= 1e-4 * diameter.abs().max((2.0 * radius).abs()).max(1e-9)
}

fn radius_and_diameter_differ(cmd: &str, radius: f64, diameter: f64) -> crate::EngineError {
    bad(
        cmd,
        format!(
            "`radius` {radius} is a diameter of {}, not the `diameter` {diameter}: give `radius` or `diameter`, not two sizes that differ",
            2.0 * radius
        ),
    )
}

pub(super) fn radius_arg(p: &Value, cmd: &str) -> Result<f64> {
    let r = match (num(p, "radius"), num(p, "diameter")) {
        // Both numbers: the radius is used, so a diameter that is not twice it would be dropped
        // without a word. Refused when they differ.
        (Some(r), Some(d)) if !radius_and_diameter_agree(r, d) => return Err(radius_and_diameter_differ(cmd, r, d)),
        (Some(r), _) => r,
        // `radius` wins over `diameter` whatever its form, so a bad one is not passed over.
        (None, _) if p.get("radius").is_some_and(|v| !v.is_null()) => return Err(bad(cmd, format!("`radius` {}", number_problem(p.get("radius"))))),
        (None, Some(d)) => d / 2.0,
        // A value that is there but is no number is not a missing one.
        _ => {
            let given = ["radius", "diameter"].into_iter().find(|k| p.get(k).is_some_and(|v| !v.is_null()));
            return Err(bad(
                cmd,
                given.map_or_else(|| "needs `radius` or `diameter`".to_string(), |k| format!("`{k}` {}", number_problem(p.get(k)))),
            ));
        }
    };
    if r > 1e-9 { Ok(r) } else { Err(bad(cmd, "radius must be positive")) }
}

/// The size of a circle: [`radius_arg`], or a `radius` / `diameter` typed as an expression over
/// the design's parameters, which is then a driving dimension on the circle (the parameter
/// `dN` holds the expression) so that the circle follows it. A bare number reads in the design's
/// unit, and an expression naming no parameter is just the number it comes to. Returns the
/// radius, and the expression with whether it is a diameter. `radius` wins over `diameter`, unless
/// only the diameter follows or defines a parameter. A `diameter` that defines one (`d = 10 mm`) is
/// never dropped: where the radius is to be used it is refused.
fn circle_size(s: &Session, p: &Value, cmd: &str) -> Result<(f64, Option<(String, bool)>)> {
    let radius_given = p.get("radius").is_some_and(|v| !v.is_null());
    let key = if radius_given { "radius" } else { "diameter" };
    let defined = if radius_given { p.get("diameter").and_then(Value::as_str).and_then(solidcraft_doc::expr::definition) } else { None };
    let dropped = |name: &str| {
        bad(
            cmd,
            format!("give `radius` or `diameter`, not both: the shape can keep only one of them, and `{name}` in the `diameter` would not be made"),
        )
    };
    if !p.get(key).is_some_and(Value::is_string) {
        if let Some((name, _)) = defined {
            return Err(dropped(name));
        }
        return Ok((radius_arg(p, cmd)?, None));
    }
    let (v, e) = length_expr(s, p, key, cmd)?;
    let r = if key == "diameter" { v / 2.0 } else { v };
    let mut size = e.map(|e| (e, key == "diameter"));
    // A `diameter` typed as an expression beside a `radius` typed as one: both read in the
    // design's unit, so they must say the same size. (A number beside an expression has no
    // common unit to compare in here.)
    if radius_given && p.get("diameter").is_some_and(Value::is_string) {
        let (d, by_diameter) = length_expr(s, p, "diameter", cmd)?;
        if !radius_and_diameter_agree(r, d) {
            return Err(radius_and_diameter_differ(cmd, r, d));
        }
        match (&size, defined) {
            (Some(_), Some((name, _))) => return Err(dropped(name)),
            (None, _) => size = by_diameter.map(|e| (e, true)),
            (Some(_), None) => {}
        }
    }
    if r >= 1e8 {
        return Err(bad(cmd, "radius must be less than 1e8"));
    }
    if r.is_nan() || r <= 1e-9 {
        return Err(bad(cmd, "radius must be positive"));
    }
    Ok((r, size))
}

/// What `e` comes to as the sketch reads it when the design is rebuilt: a bare number beside a
/// parameter is in the design's units (`1 - w` in an inch design is 1 in less `w`, #9015), where
/// [`solidcraft_doc::Document::eval`] reads it as mm. A drawing sheet (`paper`) reads its own
/// expressions in mm.
/// For a length kept in a parameter [`drawn_unit`] makes (a radius, a slot's width, an offset, a
/// fillet): a bare area or volume follows the design's length too, as that parameter reads it
/// (`sqrt(w*w + 1)` adds 1 in², not 1 mm²). Any other value is read as [`rebuilt_value`] reads it.
pub(super) fn drawn_value(doc: &solidcraft_doc::Document, e: &str, kind: Kind, paper: bool) -> solidcraft_doc::Result<f64> {
    use solidcraft_doc::expr;
    crate::cmd::features::typed(e)?;
    if paper || kind != Kind::Length || expr::references(e).is_empty() {
        return rebuilt_value(doc, e, kind, paper);
    }
    let scale = expr::unit_info(doc.units.trim()).map_or(1.0, |(_, scale)| scale);
    let defaults = expr::Defaults::for_unit(&drawn_unit(doc, e), scale);
    let (values, _) = doc.param_values();
    let look = |name: &str| values.get(name).copied().ok_or_else(|| solidcraft_doc::DocError::Expr(format!("unknown parameter `{name}`")));
    expr::eval_with_defaults(e, &look, defaults)?.to_kind_in(kind, defaults)
}

/// What `e` comes to as the rebuild reads a value kept on the sketch itself rather than in a
/// parameter (a text's position, height, angle and spacing, read again by the document's
/// `apply_text_values`): a bare number beside a parameter is in the design's units, and a bare
/// area or volume stays in mm² or mm³ ([`solidcraft_doc::Document::eval_as_features`]). A
/// drawing sheet (`paper`) reads its own expressions in mm.
pub(super) fn rebuilt_value(doc: &solidcraft_doc::Document, e: &str, kind: Kind, paper: bool) -> solidcraft_doc::Result<f64> {
    crate::cmd::features::typed(e)?;
    if paper || solidcraft_doc::expr::references(e).is_empty() {
        return doc.eval(e, kind);
    }
    solidcraft_doc::Document::eval_as_features(&doc.evaluation_values(), e, kind)
}

/// The unit of the parameter that holds a typed radius or offset: the design's, when the
/// expression names a parameter, so that a rebuild reads `1 - w` as the command did; else mm.
pub(super) fn drawn_unit(doc: &solidcraft_doc::Document, e: &str) -> String {
    if solidcraft_doc::expr::references(e).is_empty() { "mm".into() } else { solidcraft_doc::expr::length_unit_or_mm(&doc.units).to_string() }
}

/// The size `e` of a shape as its dimension keeps it: when it names a parameter, so that the shape
/// follows it, or defines one (`r = 5 mm`, #4071), which the design then stores. Any other text is
/// just the number it comes to. A drawing sheet (`paper`) defines no parameters of the design.
fn driving_size(e: String, cmd: &str, paper: bool) -> Result<Option<String>> {
    let defines = solidcraft_doc::expr::definition(&e).is_some();
    if defines && paper {
        return Err(bad(cmd, "a sheet dimension cannot define source parameters; use a paper expression or a read-only source parameter"));
    }
    Ok((defines || !solidcraft_doc::expr::references(&e).is_empty()).then_some(e))
}

/// A length `key` typed as an expression over the design's parameters: what it comes to, and
/// the expression when a dimension is to keep it ([`driving_size`]). A bare number reads in the
/// design's unit.
pub(super) fn length_expr(s: &Session, p: &Value, key: &str, cmd: &str) -> Result<(f64, Option<String>)> {
    let given = req_expr(cmd, p, key)?;
    crate::cmd::features::typed(given.as_str()).map_err(|e| bad(cmd, format!("{key}: {e}")))?;
    let e = s.doc.with_design_unit(given.as_str(), Kind::Length);
    let v = drawn_value(&s.doc, &e, Kind::Length, s.sheet_sketching()).map_err(|e| bad(cmd, format!("{key}: {e}")))?;
    Ok((v, driving_size(e, cmd, s.sheet_sketching())?))
}

/// A slot's `width`, read as [`circle_size`] reads a circle's radius (#15857): a number, or an
/// expression over the design's parameters, which is then a diameter dimension on a round end
/// (the parameter `dN` holds the expression) so that the slot follows it. A bare number typed as
/// text reads in the design's unit, and an expression naming no parameter is just the number it
/// comes to. Returns the width, and the expression when it drives the width.
pub(super) fn slot_width(s: &Session, p: &Value, cmd: &str) -> Result<(f64, Option<String>)> {
    let (w, driven) = match p.get("width") {
        Some(Value::String(_)) => {
            let given = req_expr(cmd, p, "width")?;
            crate::cmd::features::typed(given.as_str()).map_err(|e| bad(cmd, format!("width: {e}")))?;
            let e = s.doc.with_design_unit(given.as_str(), Kind::Length);
            let w = drawn_value(&s.doc, &e, Kind::Length, s.sheet_sketching()).map_err(|e| bad(cmd, format!("width: {e}")))?;
            (w, driving_size(e, cmd, s.sheet_sketching())?)
        }
        // A value that is there but is no number is not a missing one.
        Some(v) if !v.is_null() && num(p, "width").is_none() => return Err(bad(cmd, format!("`width` {}", number_problem(Some(v))))),
        _ => (num(p, "width").unwrap_or(0.0), None),
    };
    if w >= 1e9 {
        return Err(bad(cmd, "`width` must be less than 1e9"));
    }
    if w > 1e-9 { Ok((w, driven)) } else { Err(bad(cmd, "`width` must be positive")) }
}

/// The diameter dimension on round end `cap` that a slot whose width was typed as `driven` (an
/// expression naming parameters) gets: the slot follows the parameters (#15857).
pub(super) fn slot_width_dimension(
    sk: &mut Sketch,
    doc: &mut solidcraft_doc::Document,
    cap: usize,
    w: f64,
    driven: Option<&str>,
) -> Result<Option<String>> {
    let Some(e) = driven else { return Ok(None) };
    let unit = solidcraft_doc::expr::length_unit_or_mm(&doc.units).to_string();
    let pname = doc.new_model_param(e, &unit)?;
    Ok(Some(sk.add_constraint(ConstraintKind::Diameter { c: cap, value: w }, Some(pname))?))
}

/// The radius or diameter dimension on round curve `c` (radius `r` now) for a size typed as the
/// expression `e` over parameters. A model sketch defines a model parameter holding `e`. A sheet
/// sketch never changes the source design, so it keeps `e` on the dimension as its authored paper
/// expression, as a sheet dimension does, and `e` may only read source parameters.
#[allow(clippy::too_many_arguments)]
fn size_dimension(
    sk: &mut Sketch,
    doc: &mut solidcraft_doc::Document,
    paper: bool,
    cmd: &str,
    e: &str,
    diameter: bool,
    c: usize,
    r: f64,
) -> Result<String> {
    let value = if diameter { 2.0 * r } else { r };
    let mk = |v: f64| if diameter { ConstraintKind::Diameter { c, value: v } } else { ConstraintKind::Radius { c, value: v } };
    if !paper {
        let unit = solidcraft_doc::expr::length_unit_or_mm(&doc.units).to_string();
        let pname = doc.new_model_param(e, &unit)?;
        return Ok(sk.add_constraint(mk(value), Some(pname))?);
    }
    if e.len() > 4096 || e.trim().is_empty() || e.chars().any(char::is_control) {
        return Err(bad(cmd, "sheet dimension expression must be nonempty, at most 4096 bytes and contain no controls"));
    }
    if solidcraft_doc::expr::definition(e).is_some() {
        return Err(bad(cmd, "a sheet dimension cannot define source parameters; use a paper expression or a read-only source parameter"));
    }
    let wanted = crate::cmd::features::typed_value(doc, e, Kind::Length).map_err(|err| bad(cmd, format!("value: {err}")))?;
    Ok(sk.add_constraint(mk(wanted), Some(e.to_string()))?)
}

fn circle_center(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.circle.center";
    let paper = s.sheet_sketching();
    let p = &super::sketch_project::snap_points(s, p, cmd)?;
    let (r, size) = circle_size(s, p, cmd)?;
    let id = named_id(cmd, str_(p, "id"))?;
    let (out, info) = draw(s, p, cmd, |sk, doc| {
        let c = req_parg_in(sk, doc, p, "center", cmd, paper)?;
        // The origin is the sketch's frame, not a hold on the geometry: a circle centred there
        // keeps a centre of its own, tied to the origin as any other drawn geometry is, so it
        // is not fixed geometry the sketch cannot move (#5034). A centre held by a parameter or
        // by projected geometry keeps that hold: the circle follows it.
        let own = c.idx().is_some_and(|i| sk.point_index("origin") == Some(i));
        let ci = sk.add_circle(c.pos(), r, if own { None } else { c.idx() }, id.as_deref())?;
        mark_construction(sk, &[ci], p);
        // A point the circle was drawn through stays on it (#3099): with a placed centre, that
        // sets the radius.
        let mut cons = Vec::new();
        if let Some(v) = p.get("through")
            && let PArg::Ref(q, _) = parg_in(sk, doc, v, cmd, paper)?
        {
            cons.push(add_c(sk, ConstraintKind::PointOnCurve { p: q, c: ci })?);
        }
        // A size typed as an expression is a dimension driven by the parameters it names.
        if let Some((e, diameter)) = &size {
            cons.push(size_dimension(sk, doc, paper, cmd, e, *diameter, ci, r)?);
        }
        Ok((ids_of(sk, &[ci]), cons))
    })?;
    draw_reply(out, info)
}

/// A circle through `p0` and `p1`, the ends of a diameter. A coordinate typed as an expression
/// over the design's parameters fixes its end there (#29886): the ends are then points of their
/// own, `p0` on the circle, with the centre held at the middle of a construction diameter between
/// them, so the circle follows the parameters. Ends given as numbers draw the circle alone.
fn circle_two(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.circle.two_point";
    let ((a, ea), (b, eb)) = (placed_arg(s, p, "p0", cmd)?, placed_arg(s, p, "p1", cmd)?);
    let r = a.dist(b) / 2.0;
    if r < 1e-9 {
        return Err(bad(cmd, "the points must differ"));
    }
    let placed = places(&ea) || places(&eb);
    let (out, info) = draw_leaving(s, p, cmd, |sk, _| {
        let ci = sk.add_circle((a + b) * 0.5, r, None, None)?;
        mark_construction(sk, &[ci], p);
        let mut cons = Vec::new();
        let mut held = Vec::new();
        if placed {
            let centre = curve_centre(sk, ci).ok_or_else(|| bad(cmd, "the circle lost its centre"))?;
            let (q0, q1) = (sk.add_point(a, None)?, sk.add_point(b, None)?);
            let diameter = sk.add_line_pts(q0, q1, None)?;
            if let Some(c) = sk.curves.get_mut(diameter) {
                c.construction = true;
            }
            cons.push(add_c(sk, ConstraintKind::Midpoint { p: centre, l: diameter })?);
            cons.push(add_c(sk, ConstraintKind::PointOnCurve { p: q0, c: ci })?);
            // A fixed end is held already: joined to a point it lands on, it would only repeat it.
            // So is the centre between two fixed ends, and joined to a point it starts on (the
            // origin, for a circle drawn round it) it would stop the circle following them.
            if places(&ea) && places(&eb) {
                held.push(centre);
            }
            for (q, e) in [(q0, ea), (q1, eb)] {
                if places(&e) {
                    held.push(q);
                }
                place_point(sk, Some(&q), e);
            }
        }
        Ok((ids_of(sk, &[ci]), cons, held))
    })?;
    draw_reply(out, info)
}

/// Circle through three points.
pub(super) fn circumcircle(a: Vec2, b: Vec2, c: Vec2) -> Option<(Vec2, f64)> {
    let d = 2.0 * (a.x * (b.y - c.y) + b.x * (c.y - a.y) + c.x * (a.y - b.y));
    if d.abs() < 1e-12 {
        return None;
    }
    let (a2, b2, c2) = (a.len2(), b.len2(), c.len2());
    let ux = (a2 * (b.y - c.y) + b2 * (c.y - a.y) + c2 * (a.y - b.y)) / d;
    let uy = (a2 * (c.x - b.x) + b2 * (a.x - c.x) + c2 * (b.x - a.x)) / d;
    let o = Vec2::new(ux, uy);
    let r = o.dist(a);
    (o.is_finite() && r.is_finite() && r < 1e8).then_some((o, r))
}

fn circle_three(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.circle.three_point";
    let p = &super::sketch_project::snap_points(s, p, cmd)?;
    let (out, info) = draw(s, p, cmd, |sk, doc| {
        let (a, b, c) = (req_parg(sk, doc, p, "p0", cmd)?, req_parg(sk, doc, p, "p1", cmd)?, req_parg(sk, doc, p, "p2", cmd)?);
        let (o, r) = circumcircle(a.pos(), b.pos(), c.pos()).ok_or_else(|| bad(cmd, "the points are collinear"))?;
        let ci = sk.add_circle(o, r, None, None)?;
        mark_construction(sk, &[ci], p);
        // A click snapped to a point keeps the circle on it (#9858), as the centre circle's
        // `through` click does (#3099) and the 3-Point Arc's clicks do.
        let mut cons = Vec::new();
        for q in [a, b, c] {
            if let Some(point) = q.idx() {
                cons.push(add_c(sk, ConstraintKind::PointOnCurve { p: point, c: ci })?);
            }
        }
        Ok((ids_of(sk, &[ci]), cons))
    })?;
    draw_reply(out, info)
}

fn arc_three(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.arc.three_point";
    let paper = s.sheet_sketching();
    let p = &super::sketch_project::snap_points(s, p, cmd)?;
    let id = named_id(cmd, str_(p, "id"))?;
    let (out, info) = draw(s, p, cmd, |sk, doc| {
        let (a, b) = (req_parg_in(sk, doc, p, "start", cmd, paper)?, req_parg_in(sk, doc, p, "end", cmd, paper)?);
        let t = req_parg_in(sk, doc, p, "through", cmd, paper)?;
        let (o, _) = circumcircle(a.pos(), t.pos(), b.pos()).ok_or_else(|| bad(cmd, "the points are collinear"))?;
        // Counter-clockwise from start to end must pass the through point; otherwise swap.
        let ang = |q: Vec2| (q - o).angle();
        let ccw_span = |from: f64, to: f64| (to - from).rem_euclid(std::f64::consts::TAU);
        let ccw = ccw_span(ang(a.pos()), ang(t.pos())) < ccw_span(ang(a.pos()), ang(b.pos()));
        let (s0, e0) = if ccw { (a, b) } else { (b, a) };
        let ci = sk.add_arc(o, s0.pos(), e0.pos(), [None, s0.idx(), e0.idx()], id.as_deref())?;
        if let Some(c) = sk.curves.get_mut(ci) {
            c.reversed = !ccw;
        }
        mark_construction(sk, &[ci], p);
        let mut cons = Vec::new();
        if let Some(point) = t.idx() {
            cons.push(add_c(sk, ConstraintKind::PointOnCurve { p: point, c: ci })?);
        }
        Ok((ids_of(sk, &[ci]), cons))
    })?;
    draw_reply(out, info)
}

fn arc_center(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.arc.center_point";
    let paper = s.sheet_sketching();
    let p = &super::sketch_project::snap_points(s, p, cmd)?;
    let id = named_id(cmd, str_(p, "id"))?;
    let sweep = p.get("sweep").filter(|v| !v.is_null()).map(|_| number_or(p, "sweep", 0.0, cmd)).transpose()?;
    // Where the arc ends, and what to say when that is not the `end` given (#38824).
    let (mut real_end, mut warnings) = (None, Vec::new());
    let (out, info) = draw(s, p, cmd, |sk, doc| {
        let c = req_parg_in(sk, doc, p, "center", cmd, paper)?;
        let a = req_parg_in(sk, doc, p, "start", cmd, paper)?;
        if let Some(sw) = sweep {
            // Start point and signed sweep (degrees); clockwise arcs keep `<id>.start` at the start.
            if !(sw.abs() > 1e-9 && sw.abs() < 360.0) {
                return Err(bad(cmd, "`sweep` must be between -360 and 360 degrees (not 0)"));
            }
            let end = c.pos() + Vec2::from_angle((a.pos() - c.pos()).angle() + sw.to_radians()) * a.pos().dist(c.pos());
            // The sweep decides the end, so an `end` beside it that lies elsewhere, or a
            // `clockwise` that turns the other way, would be dropped without a word.
            if p.get("end").is_some_and(|v| !v.is_null()) {
                let given = req_parg_in(sk, doc, p, "end", cmd, paper)?;
                // `end` only gives a direction from the centre: bring it to the radius, then compare.
                // Two ends agree when their rays lie within 1e-3 rad (the chord at the radius is
                // 1e-3 of it), so an `end` rounded to three or four figures, as scripts write
                // it, still draws; only an end on a clearly different ray is refused.
                let (radius, reach) = (a.pos().dist(c.pos()), given.pos().dist(c.pos()));
                // An end on the centre has no direction, so it cannot agree with the sweep's.
                if reach <= 1e-9 {
                    return Err(bad(
                        cmd,
                        format!(
                            "`end` [{}, {}] is at the centre, so it names no direction: give an `end` away from the centre, or `sweep` alone",
                            given.pos().x,
                            given.pos().y
                        ),
                    ));
                }
                if (c.pos() + (given.pos() - c.pos()) * (radius / reach)).dist(end) > 1e-3 * radius {
                    return Err(bad(
                        cmd,
                        format!(
                            "`sweep` {sw} ends the arc at [{}, {}], not at `end` [{}, {}]: give `end` or `sweep`, not two that differ",
                            end.x,
                            end.y,
                            given.pos().x,
                            given.pos().y
                        ),
                    ));
                }
            }
            if sw > 0.0 && bool_(p, "clockwise").unwrap_or(false) {
                return Err(bad(
                    cmd,
                    format!("`clockwise` turns the arc the other way from `sweep` {sw}: give a negative `sweep`, or drop `clockwise`"),
                ));
            }
            let cid = match &id {
                Some(i) => i.clone(),
                None => sk.fresh("a")?,
            };
            let ai = match a.idx() {
                Some(i) => i,
                None => sk.add_point(a.pos(), Some(&format!("{cid}.start")))?,
            };
            let bi = sk.add_point(end, Some(&format!("{cid}.end")))?;
            let ci = if sw > 0.0 {
                sk.add_arc(c.pos(), a.pos(), end, [c.idx(), Some(ai), Some(bi)], Some(&cid))?
            } else {
                let ci = sk.add_arc(c.pos(), end, a.pos(), [c.idx(), Some(bi), Some(ai)], Some(&cid))?;
                if let Some(cu) = sk.curves.get_mut(ci) {
                    cu.reversed = true;
                }
                ci
            };
            mark_construction(sk, &[ci], p);
            real_end = Some(end);
            // An `end` beside the sweep agrees with its direction, and may still be off the radius.
            if p.get("end").is_some_and(|v| !v.is_null()) {
                warnings.extend(arc_end_warning(&cid, end, req_parg_in(sk, doc, p, "end", cmd, paper)?.pos()));
            }
            return Ok((ids_of(sk, &[ci]), Vec::new()));
        }
        let b = req_parg_in(sk, doc, p, "end", cmd, paper)?;
        let r = a.pos().dist(c.pos());
        let end = c.pos() + (b.pos() - c.pos()).normalized().ok_or_else(|| bad(cmd, "`end` must not be on `center`"))? * r;
        // Clockwise from start to end (#6645): stored counter-clockwise from the end and reversed,
        // as a negative sweep is. The start keeps the radius and `<id>.start`.
        let ci = if bool_(p, "clockwise").unwrap_or(false) {
            let cid = match &id {
                Some(i) => i.clone(),
                None => sk.fresh("a")?,
            };
            let ai = match a.idx() {
                Some(i) => i,
                None => sk.add_point(a.pos(), Some(&format!("{cid}.start")))?,
            };
            let bi = match b.idx() {
                Some(i) => i,
                None => sk.add_point(end, Some(&format!("{cid}.end")))?,
            };
            let ci = sk.add_arc(c.pos(), end, a.pos(), [c.idx(), Some(bi), Some(ai)], Some(&cid))?;
            if let Some(cu) = sk.curves.get_mut(ci) {
                cu.reversed = true;
            }
            ci
        } else {
            sk.add_arc(c.pos(), a.pos(), b.pos(), [c.idx(), a.idx(), b.idx()], id.as_deref())?
        };
        mark_construction(sk, &[ci], p);
        let ids = ids_of(sk, &[ci]);
        // A point of the sketch given as the end is the arc's end itself, wherever the solve puts it.
        if b.idx().is_none() {
            real_end = Some(end);
            if let Some(arc) = ids.first() {
                warnings.extend(arc_end_warning(arc, end, b.pos()));
            }
        }
        Ok((ids, Vec::new()))
    })?;
    let drawn = DrawResult { curves: out.0, constraints: out.1, sketch: info, created: None, param_warnings: Vec::new() };
    serde_json::to_value(CenterArcResult { drawn, end: real_end.map(|p| [p.x, p.y]), warnings }).map_err(|e| EngineError::Other(e.to_string()))
}

/// What to say when the arc `arc` ends at `end`, farther from the `end` a caller gave than the
/// sketch joins endpoints by itself (#38824).
fn arc_end_warning(arc: &str, end: Vec2, given: Vec2) -> Option<String> {
    let off = given.dist(end);
    (off > solidcraft_sketch::ENDPOINT_JOIN_TOL).then(|| {
        format!(
            "the arc ends at [{:.6}, {:.6}], {off:.6} mm from the `end` given, [{}, {}]: `end` only sets the direction, and the arc keeps its own radius. Start the next curve at \"{arc}.end\" to join it",
            end.x, end.y, given.x, given.y
        )
    })
}

/// A polygon's corners on a circle of `r_vertex` round `center`, `n` of them, the first at angle
/// `start`. `size` is the expression the size was typed as when it names parameters (with whether
/// it is a diameter): the construction circle that holds the polygon to its centre then gets a
/// dimension driven by it, so the polygon follows the parameters (#20920). The centre's
/// expressions, when it was typed with any, fix it where they put it, so it follows them (#29886).
fn polygon(
    s: &mut Session,
    p: &Value,
    cmd: &str,
    (center, center_exprs): (Vec2, PointExprs),
    r_vertex: f64,
    start: f64,
    n: usize,
    inscribed: bool,
    size: Option<(String, bool)>,
) -> Result<Value> {
    let mut support_circle = String::new();
    let paper = s.sheet_sketching();
    let centre_placed = places(&center_exprs);
    let (out, info) = draw_leaving(s, p, cmd, |sk, doc| {
        let mut held = Vec::new();
        let corners: Vec<Vec2> = (0..n).map(|i| center + Vec2::from_angle(start + std::f64::consts::TAU * i as f64 / n as f64) * r_vertex).collect();
        let (l, pts) = polygon_lines(sk, &corners)?;
        let mut cons = Vec::new();
        for w in l.windows(2) {
            if let [a, b] = w {
                cons.push(add_c(sk, ConstraintKind::Equal { a: *a, b: *b })?);
            }
        }
        // Construction circle tying the polygon to its centre.
        let rc = if inscribed { r_vertex } else { r_vertex * (std::f64::consts::PI / n as f64).det_cos() };
        let circ = sk.add_circle(center, rc, None, None)?;
        support_circle = sk.curves.get(circ).map(|c| c.id.clone()).unwrap_or_default();
        place_point(sk, curve_centre(sk, circ).as_ref(), center_exprs);
        if let Some(cu) = sk.curves.get_mut(circ) {
            cu.construction = true;
        }
        if inscribed {
            for pt in &pts {
                cons.push(add_c(sk, ConstraintKind::PointOnCurve { p: *pt, c: circ })?);
            }
        } else {
            // Equal sides tangent to one circle don't make a polygon regular: every other corner
            // stays free (a rhombus round a circle), and a drag pulled it out of shape (#7395).
            // The corners on a second circle, concentric, make it regular as the inscribed one
            // is; one side tangent to the support circle then sets its size (the others follow).
            let corner = sk.add_circle(center, r_vertex, None, None)?;
            if let Some(cu) = sk.curves.get_mut(corner) {
                cu.construction = true;
            }
            cons.push(add_c(sk, ConstraintKind::Concentric { a: circ, b: corner })?);
            // Concentric with the fixed centre, this circle's own centre is held there already:
            // joined to a point it starts on (the origin) it would stop the polygon following.
            if centre_placed {
                held.extend(curve_centre(sk, corner));
            }
            for pt in &pts {
                cons.push(add_c(sk, ConstraintKind::PointOnCurve { p: *pt, c: corner })?);
            }
            if let Some(first) = l.first() {
                cons.push(add_c(sk, ConstraintKind::Tangent { a: *first, b: circ })?);
            }
        }
        if let Some((e, diameter)) = &size {
            cons.push(size_dimension(sk, doc, paper, cmd, e, *diameter, circ, rc)?);
        }
        Ok((ids_of(sk, &l), cons, held))
    })?;
    let reply = PolygonResult { curves: out.0, constraints: out.1, sketch: info, support_circle, created: None, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

fn sides(p: &Value, cmd: &str) -> Result<usize> {
    match p.get("sides") {
        None | Some(Value::Null) => sides_count(6.0, cmd),
        // A value that is there but is no number is not a missing one: never six sides instead.
        Some(_) => sides_count(num(p, "sides").unwrap_or(f64::NAN), cmd),
    }
}

/// A number under `key` that may be left out (absent or null): `default` then. A value given
/// that is no number, or one past 1e9, is refused naming it, never read as left out.
pub(super) fn number_or(p: &Value, key: &str, default: f64, cmd: &str) -> Result<f64> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => {
            num(p, key).ok_or_else(|| bad(cmd, format!("`{key}` must be a number{}", if v.is_number() { " between -1e9 and 1e9" } else { "" })))
        }
    }
}

/// `sides` of a polygon typed as an expression over the design's parameters, or as a number. The
/// count is read when the polygon is drawn: the sketch has no way to add or remove sides when a
/// parameter changes later (a circular sketch pattern's `count` is what follows one).
fn sides_expr(s: &Session, p: &Value, cmd: &str) -> Result<usize> {
    if !p.get("sides").is_some_and(Value::is_string) {
        return sides(p, cmd);
    }
    let e = req_expr(cmd, p, "sides")?;
    let n = crate::cmd::features::typed_value(&s.doc, &e, Kind::Unitless).map_err(|e| bad(cmd, format!("sides: {e}")))?;
    sides_count(n, cmd)
}

fn sides_count(n: f64, cmd: &str) -> Result<usize> {
    if !(3.0..=200.0).contains(&n) || n.fract() != 0.0 {
        return Err(bad(cmd, "sides must be an integer from 3 to 200"));
    }
    Ok(n as usize)
}

fn polygon_inscribed(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.polygon.inscribed";
    let c = placed_arg(s, p, "center", cmd)?;
    let r = radius_arg(p, cmd)?;
    let n = sides(p, cmd)?;
    let a = number_or(p, "angle", 90.0, cmd)?.to_radians();
    polygon(s, p, cmd, c, r, a, n, true, None)
}

fn polygon_circumscribed(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.polygon.circumscribed";
    let c = placed_arg(s, p, "center", cmd)?;
    let (r, size) = circle_size(s, p, cmd)?;
    let n = sides_expr(s, p, cmd)?;
    let a = number_or(p, "angle", 90.0, cmd)?.to_radians();
    polygon(s, p, cmd, c, r / (std::f64::consts::PI / n as f64).det_cos(), a + std::f64::consts::PI / n as f64, n, false, size)
}

fn polygon_edge(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.polygon.edge";
    let (a, b) = (req_vec2(cmd, p, "p0")?, req_vec2(cmd, p, "p1")?);
    let n = sides(p, cmd)?;
    let e = a.dist(b);
    if e < 1e-9 {
        return Err(bad(cmd, "the points must differ"));
    }
    let rv = e / (2.0 * (std::f64::consts::PI / n as f64).det_sin());
    let apothem = rv * (std::f64::consts::PI / n as f64).det_cos();
    let mid = (a + b) * 0.5;
    let dir = (b - a).normalized().unwrap_or(Vec2::X);
    let center = mid + dir.perp() * apothem;
    let start = (a - center).angle();
    polygon(s, p, cmd, (center, PointExprs::default()), rv, start, n, true, None)
}

/// The centre point of arc `a` (`None`: not an arc).
fn arc_centre(sk: &Sketch, a: usize) -> Option<usize> {
    match sk.curves.get(a).map(|c| &c.kind) {
        Some(CurveKind::Arc { c, .. }) => Some(*c),
        _ => None,
    }
}

/// The centre point of circle or arc `c` (`None`: neither).
fn curve_centre(sk: &Sketch, c: usize) -> Option<usize> {
    match sk.curves.get(c).map(|c| &c.kind) {
        Some(CurveKind::Circle { c, .. }) => Some(*c),
        _ => arc_centre(sk, c),
    }
}

/// Point `k` of a slot or a polygon, read as a rectangle's corner is ([`corner_arg`]): `[x, y]`
/// of numbers, or with a coordinate typed as an expression over the design's parameters or the
/// sketch's other points, which the point then follows (#29886).
pub(super) fn placed_arg(s: &Session, p: &Value, k: &str, cmd: &str) -> Result<(Vec2, PointExprs)> {
    let sk = sketch_store::read_for_command(s, p, cmd)?;
    corner_arg(&s.doc, &sk, p, k, cmd, s.sheet_sketching())
}

/// The expressions that place a straight slot's points ([`slot`]), each pair kept for the point
/// it fixes: the arc centres at the `p0` and `p1` ends (Center to Center), the slot's middle
/// (Center Point), or the outer ends of its length (Overall). Empty: the slot is drawn free, as
/// before (#29886).
#[derive(Clone, Debug, Default)]
pub(super) struct SlotPlaced {
    pub(super) centres: [PointExprs; 2],
    pub(super) middle: PointExprs,
    pub(super) ends: [PointExprs; 2],
    pub(super) overall: Option<[Vec2; 2]>,
}

/// Whether `e` names anything for a point to follow.
fn places(e: &PointExprs) -> bool {
    e.x.is_some() || e.y.is_some()
}

/// A straight slot: two lines and two equal arc caps, tangent where they meet, plus its middle
/// (#7908): a point held at the midpoint of a construction line between the arc centres, so it
/// stays in the middle however the slot is edited or dragged. The middle adds no freedom.
/// `driven` is the width's expression when it names parameters ([`slot_width`]); `placed`, the
/// expressions of the points the slot was given by.
pub(super) fn slot(s: &mut Session, p: &Value, cmd: &str, c0: Vec2, c1: Vec2, w: f64, driven: Option<&str>, placed: SlotPlaced) -> Result<Value> {
    let reply = slot_parts(s, p, cmd, c0, c1, w, driven, placed)?;
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// What [`slot`] adds: the curve and constraint ids, and the sketch's solve.
pub(super) fn slot_parts(
    s: &mut Session,
    p: &Value,
    cmd: &str,
    c0: Vec2,
    c1: Vec2,
    w: f64,
    driven: Option<&str>,
    placed: SlotPlaced,
) -> Result<crate::schema::sketch_shapes::SlotResult> {
    let h = w / 2.0;
    let d = (c1 - c0).normalized().ok_or_else(|| bad(cmd, "the slot ends must differ"))?;
    let n = d.perp();
    let mut extra = (None, None);
    let (out, info) = draw_leaving(s, p, cmd, |sk, doc| {
        let pts: Vec<usize> =
            [c0 - n * h, c1 - n * h, c1 + n * h, c0 + n * h].iter().map(|q| sk.add_point(*q, None)).collect::<std::result::Result<_, _>>()?;
        let (p0, p1, p2, p3) = (pts[0], pts[1], pts[2], pts[3]);
        let l1 = sk.add_line_pts(p0, p1, None)?;
        let a1 = sk.add_arc(c1, c1 - n * h, c1 + n * h, [None, Some(p1), Some(p2)], None)?;
        let l2 = sk.add_line_pts(p2, p3, None)?;
        let a0 = sk.add_arc(c0, c0 + n * h, c0 - n * h, [None, Some(p3), Some(p0)], None)?;
        let mut cons = Vec::new();
        for (l, a) in [(l1, a1), (l2, a1), (l1, a0), (l2, a0)] {
            cons.push(add_c(sk, ConstraintKind::Tangent { a: l, b: a })?);
        }
        cons.push(add_c(sk, ConstraintKind::Equal { a: a0, b: a1 })?);
        let (k0, k1) = arc_centre(sk, a0).zip(arc_centre(sk, a1)).ok_or_else(|| bad(cmd, "the slot caps lost their centres"))?;
        // Points typed with expressions are fixed where they put them, and follow them (#29886).
        let SlotPlaced { centres: [e0, e1], middle, ends, overall } = placed;
        // An Overall Slot always keeps points at its two outer ends and spans its construction
        // centre line between them through both arc centres (#35713); the other straight slots
        // span between the arc centres (#7908). Allocate `mid` before the outer ends so its id
        // stays unchanged.
        let (axis, mid, end_pts) = if let Some([p0, p1]) = overall {
            let mid = sk.add_point((c0 + c1) * 0.5, None)?;
            let end0 = sk.add_point(p0, None)?;
            let end1 = sk.add_point(p1, None)?;
            let axis = sk.add_line_pts(end0, end1, None)?;
            // Hold each outer end at its cap arc's midpoint (uniquely the outer extreme, so it
            // cannot flip to the inner intersection on the supporting circle like PointOnCurve).
            cons.push(add_c(sk, ConstraintKind::Midpoint { p: end0, l: a0 })?);
            cons.push(add_c(sk, ConstraintKind::Midpoint { p: end1, l: a1 })?);
            (axis, mid, Some([end0, end1]))
        } else {
            let axis = sk.add_line_pts(k0, k1, None)?;
            let mid = sk.add_point((c0 + c1) * 0.5, None)?;
            (axis, mid, None)
        };
        if let Some(c) = sk.curves.get_mut(axis) {
            c.construction = true;
        }
        cons.push(add_c(sk, ConstraintKind::Midpoint { p: mid, l: axis })?);
        // A middle between two fixed caps, or two fixed ends, is held there already: joined to a
        // point it lands on (the origin, for a slot drawn round it), it would only be redundant.
        let mut held = Vec::new();
        if (places(&e0) && places(&e1)) || ends.iter().all(places) {
            held.push(mid);
        }
        // So is a cap's centre that the fixed middle and the other fixed cap mirror it to.
        if places(&middle) {
            for (k, other) in [(k0, &e1), (k1, &e0)] {
                if places(other) {
                    held.push(k);
                }
            }
        }
        place_point(sk, Some(&k0), e0);
        place_point(sk, Some(&k1), e1);
        place_point(sk, Some(&mid), middle);
        if let Some([end0, end1]) = end_pts {
            for (exprs, end) in ends.into_iter().zip([end0, end1]) {
                if places(&exprs) {
                    place_point(sk, Some(&end), exprs);
                }
            }
        }
        cons.extend(slot_width_dimension(sk, doc, a1, w, driven)?);
        extra = (sk.curves.get(axis).map(|c| c.id.clone()), sk.points.get(mid).map(|q| q.id.clone()));
        Ok((ids_of(sk, &[l1, a1, l2, a0]), cons, held))
    })?;
    Ok(crate::schema::sketch_shapes::SlotResult {
        drawn: DrawResult { curves: out.0, constraints: out.1, sketch: info, created: None, param_warnings: Vec::new() },
        centre_line: extra.0,
        middle: extra.1,
    })
}

fn slot_c2c(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.slot.center_to_center";
    let ((a, ea), (b, eb)) = (placed_arg(s, p, "p0", cmd)?, placed_arg(s, p, "p1", cmd)?);
    let (w, driven) = slot_width(s, p, cmd)?;
    slot(s, p, cmd, a, b, w, driven.as_deref(), SlotPlaced { centres: [ea, eb], ..SlotPlaced::default() })
}

fn slot_overall(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.slot.overall";
    let ((a, ea), (b, eb)) = (placed_arg(s, p, "p0", cmd)?, placed_arg(s, p, "p1", cmd)?);
    let (w, driven) = slot_width(s, p, cmd)?;
    let d = (b - a).normalized().ok_or_else(|| bad(cmd, "the slot ends must differ"))?;
    if a.dist(b) <= w {
        return Err(bad(cmd, "the slot must be longer than it is wide"));
    }
    slot(
        s,
        p,
        cmd,
        a + d * (w / 2.0),
        b - d * (w / 2.0),
        w,
        driven.as_deref(),
        SlotPlaced { ends: [ea, eb], overall: Some([a, b]), ..SlotPlaced::default() },
    )
}

fn draw_point(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.point";
    let paper = s.sheet_sketching();
    let id = named_id(cmd, str_(p, "id"))?;
    // A point snapped while drawing (`"mid:<line>"`, `"on:<curve>:x,y"`, `"x:<a>+<b>:x,y"`, a
    // model vertex or edge): the snap makes it, held by its constraint, as it does for a line's
    // end. Taken as bare coordinates it was free to move off the midpoint or crossing it was put
    // on (#4691, #15387).
    let snapped = p.get("point").is_some_and(is_snap);
    if snapped {
        let given = p.get("point").cloned().unwrap_or(Value::Null);
        let p = &super::sketch_project::snap_points(s, p, cmd)?;
        // A snap it can't read is left as it was given, which names no point: refused, as a line's
        // end refuses it, rather than answered as if a point had been made.
        let made = str_(p, "point")
            .filter(|_| p.get("point") != Some(&given))
            .filter(|id| {
                sketch_store::target(s, p, cmd)
                    .ok()
                    .and_then(|sid| sketch_store::read(&s.doc, sid).ok())
                    .is_some_and(|sk| sk.resolve_point(id).is_some())
            })
            .map(str::to_string);
        let Some(pid) = made else {
            return Err(bad(
                cmd,
                format!(
                    "`point` {given} is not a snap it takes: \"mid:<line>\", \"on:<curve>:x,y\", \"x:<a>+<b>:x,y\", \"vertex:x,y,z\", {{vertex: [x,y,z]}} or {{on_edge: [x,y,z]}}"
                ),
            ));
        };
        let ((), info) = edit(s, p, cmd, false, |_, _| Ok(()))?;
        return point_reply(pid, Vec::new(), info);
    }
    let ((pid, cons), info) = edit(s, p, cmd, false, |sk, doc| {
        let (at, exprs) = match expr_point_in(doc, sk, p.get("point").unwrap_or(&Value::Null), cmd, paper)? {
            Some(placed) => placed,
            None => (req_vec2(cmd, p, "point")?, None),
        };
        // An `id` that names a point already held in place puts that point somewhere else, or on
        // other expressions, and keeps its id and the constraints on it (it is not drawn again).
        if let Some(name) = id.as_deref()
            && let Some(held) = sk.point_index(name).filter(|q| held_in_place(sk, *q))
        {
            replace_held_point(sk, held, at, exprs, cmd)?;
            return Ok((name.to_string(), Vec::new()));
        }
        let i = match exprs {
            Some(exprs) => add_placed_point(sk, at, exprs, id.as_deref())?,
            None => sk.add_point(at, id.as_deref())?,
        };
        let mut tracked = [i];
        // A point given an id keeps it: merged into the point it lands on, the id would be gone.
        let keep: &[usize] = if id.is_some() { &[i] } else { &[] };
        let cons = connect_points_keeping(sk, i, p, &[], keep, &mut tracked)?;
        Ok((sk.points.get(tracked[0]).map(|q| q.id.clone()).unwrap_or_default(), cons))
    })?;
    point_reply(pid, cons, info)
}

/// Point `q` is one a command can put somewhere else on purpose: fixed (by its flag, by its
/// expressions or by a Fix constraint), not the origin and not projected.
fn held_in_place(sk: &Sketch, q: usize) -> bool {
    q != 0
        && sk.points.get(q).is_some_and(|pt| pt.link.is_none() && (pt.fixed || sk.constraints.iter().any(|c| c.kind == ConstraintKind::Fix { p: q })))
}

/// Puts held point `q` ([`held_in_place`]) at `at`, placed by `exprs` when it has them (else by
/// plain numbers, the expressions it had dropped), keeping its id and its other constraints.
fn replace_held_point(sk: &mut Sketch, q: usize, at: Vec2, exprs: Option<PointExprs>, cmd: &str) -> Result<()> {
    let id = sk.points.get(q).map(|pt| pt.id.clone()).unwrap_or_default();
    // Their points are placed by formulas, or by the curves they came from, at every solve.
    if let Some(eq) = sk.equations.iter().find(|e| sk.curve_index(&e.curve).and_then(|ci| sk.curves.get(ci)).is_some_and(|c| c.kind.uses(q))) {
        return Err(bad(
            cmd,
            format!(
                "point `{id}` is placed by the equation of curve `{}`, so it cannot be put elsewhere; edit or delete the equation curve",
                eq.curve
            ),
        ));
    }
    if let Some(curve) = sk.offset_pinned_point_curve(q) {
        return Err(bad(
            cmd,
            format!(
                "point `{id}` is placed by the offset of curve `{curve}`, so it cannot be put elsewhere; use Break Offset Association to free it"
            ),
        ));
    }
    let placed = exprs.is_some();
    if let Some(pt) = sk.points.get_mut(q) {
        pt.pos = at;
        pt.exprs = exprs.map(Box::new);
        pt.fixed |= placed;
    }
    // The expressions hold the point now: a Fix constraint beside them would only repeat them.
    if placed {
        sk.constraints.retain(|c| c.kind != ConstraintKind::Fix { p: q });
    }
    Ok(())
}

/// The reply of `sketch.point`, built from [`PointResult`].
fn point_reply(point: String, constraints: Vec<String>, sketch: Value) -> Result<Value> {
    let reply = PointResult { point, constraints, sketch, created: None, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

// ---------------------------------------------------------------------------------------------
// Constraints

/// A command's reply as JSON: they build their replies from the types their output schemas
/// describe, so the two can't drift apart.
fn reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

/// [`constrain`], replying as the commands that add one constraint do.
pub(super) fn constrain_reply(s: &mut Session, p: &Value, cmd: &str, f: impl FnOnce(&mut Sketch) -> Result<ConstraintKind>) -> Result<Value> {
    let made = constrain(s, p, cmd, f)?;
    reply(cmd, ConstraintResult { made, param_warnings: Vec::new() })
}

/// The constraint a command added and, when the sketch already determined it, what determines it.
fn constrained(p: &Value, cmd: &str, id: String, info: Value, by: Option<Vec<String>>) -> Result<Constrained> {
    let Some(by) = by else { return Ok(Constrained { constraint: id, sketch: info, redundant: None, determined_by: None }) };
    keep_redundant(p, cmd, &by)?;
    Ok(Constrained { constraint: id, sketch: info, redundant: Some(true), determined_by: Some(by) })
}

fn constrain(s: &mut Session, p: &Value, cmd: &str, f: impl FnOnce(&mut Sketch) -> Result<ConstraintKind>) -> Result<Constrained> {
    let mut before = None;
    let mut residual = None;
    let (id, info) = edit(s, p, cmd, true, |sk, _| {
        let k = f(sk)?;
        // Ordinary calls keep consistent redundant constraints, as on other fixed geometry.
        // Callers can explicitly request the stricter policy without changing that default.
        if str_(p, "if_redundant").is_some_and(|m| m.eq_ignore_ascii_case("refuse")) && only_projections(sk, &k) {
            return Err(bad(cmd, PROJECTED_ONLY));
        }
        let rep = solve(&mut sk.clone());
        before = Some(rep.clone());
        let order = entity_order(sk, p);
        let id = add_c(sk, k)?;
        residual = residual_of(sk, &id);
        // A constraint that already holds needs nothing moved (even when both entities are
        // fully determined: it is then redundant, see `redundancy`).
        let holds = residual.is_some_and(|r| r <= solidcraft_sketch::CONSISTENT);
        if let Some((first, second)) = order.filter(|_| !holds) {
            apply_in_order(sk, &rep, &[first], second, cmd, std::slice::from_ref(&id))?;
        }
        Ok(id)
    })?;
    let by = redundancy(s, p, cmd, before, &info, residual, &id)?;
    constrained(p, cmd, id, info, by)
}

/// Why Fix changes nothing on projected geometry.
pub(super) const PROJECTED_FIXED: &str =
    "projected geometry is always fixed where its source puts it; Break Link turns it into geometry you can fix and move";

/// Why a constraint on projected geometry alone is refused.
const PROJECTED_ONLY: &str = "projected geometry stays where its source puts it, so a constraint only between projections can change nothing;      constrain the sketch's own geometry to the projection instead";

/// Every entity `k` refers to is held in place (fixed or projected) and at least one is
/// projected: nothing it names can move, so it can only restate the source or conflict with it.
pub(super) fn only_projections(sk: &Sketch, k: &ConstraintKind) -> bool {
    let (points, curves) = (std::cell::RefCell::new(Vec::new()), std::cell::RefCell::new(Vec::new()));
    k.clone().remap(
        &|p| {
            points.borrow_mut().push(p);
            Some(p)
        },
        &|c| {
            curves.borrow_mut().push(c);
            Some(c)
        },
    );
    let (points, curves) = (points.into_inner(), curves.into_inner());
    let projected = points.iter().any(|p| sk.points.get(*p).is_some_and(|q| q.link.is_some())) || curves.iter().any(|c| sk.is_linked_curve(*c));
    projected && points.iter().all(|p| sk.point_locked(*p)) && curves.iter().all(|c| sk.curve_locked(*c))
}

/// A sketch entity a constraint is applied to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Ent {
    Point(usize),
    Curve(usize),
}

fn ent(sk: &Sketch, r: &str) -> Option<Ent> {
    sk.resolve_point(r).map(Ent::Point).or_else(|| sk.curve_index(r).or_else(|| sk.sketch_axis_curve(r)).map(Ent::Curve))
}

/// The entities of a two-entity constraint in the order they were picked (`a` then `b`, or
/// `point` then `line`).
fn entity_order(sk: &Sketch, p: &Value) -> Option<(Ent, Ent)> {
    let r = |k: &str| p.get(k).and_then(Value::as_str).and_then(|r| ent(sk, r));
    Some((r("a").or_else(|| r("point"))?, r("b").or_else(|| r("line"))?))
}

/// Held in place: fixed or projected, or fully determined by the constraints already there.
fn ent_locked(sk: &Sketch, rep: &SolveReport, e: Ent) -> bool {
    match e {
        Ent::Point(i) => sk.point_locked(i) || rep.point_determined.get(i).copied().unwrap_or(false),
        Ent::Curve(c) => sk.curve_locked(c) || rep.curve_determined.get(c).copied().unwrap_or(false),
    }
}

/// Hold entities: their points, and with `radius` their radii too.
fn hold_of(sk: &Sketch, ents: &[Ent], radius: bool) -> Hold {
    let mut h = Hold::default();
    for e in ents {
        match *e {
            Ent::Point(i) => h.points.push(i),
            Ent::Curve(c) => {
                h.points.extend(sk.curves.get(c).map(|c| c.kind.point_ids()).unwrap_or_default());
                h.radii.push(c);
            }
        }
    }
    if !radius {
        h.radii.clear();
    }
    h
}

/// Did a solve shrink a line or an arc to nothing (a degenerate way to satisfy tangency)?
fn collapsed(before: &Sketch, after: &Sketch) -> bool {
    let size = |sk: &Sketch, i: usize| match sk.curves.get(i).map(|c| &c.kind) {
        Some(CurveKind::Line { .. }) => line_pts(sk, i).map(|(a, b)| a.dist(b)),
        Some(CurveKind::Arc { .. } | CurveKind::Circle { .. }) => sk.radius(i),
        _ => sk.lead_in_round(i).map(|(_, r)| r),
    };
    (0..before.curves.len()).any(|i| match (size(before, i), size(after, i)) {
        (Some(b), Some(a)) => b > 1e-6 && a < b * 1e-3,
        _ => false,
    })
}

/// Keep an entity's size while it moves: a line's length (circles keep their radius by holding
/// it).
fn keep_size(sk: &Sketch, e: Ent) -> Vec<ConstraintKind> {
    match (
        e,
        line_pts(
            sk,
            match e {
                Ent::Curve(c) => c,
                Ent::Point(_) => usize::MAX,
            },
        ),
    ) {
        (Ent::Curve(l), Some((a, b))) => vec![ConstraintKind::Length { l, value: a.dist(b) }],
        _ => Vec::new(),
    }
}

/// Satisfy a just-added constraint the way a dimensional-constraint tool applies it: the first-picked entities stay
/// put and only the second moves (first keeping its size, so it turns and slides, then also
/// resizing).
/// If the second can't move (fixed, projected or fully determined), the first moves instead;
/// if neither can, the constraint conflicts and nothing changes. Everything else moves as
/// little as it can. Later solves are ordinary ones (nothing is held).
/// `new` are the ids of the constraints the command just added: the refusal names the
/// constraints the new one conflicts with, never the new one's own id (#9735).
pub(super) fn apply_in_order(sk: &mut Sketch, rep: &SolveReport, first: &[Ent], second: Ent, cmd: &str, new: &[String]) -> Result<()> {
    apply_in_order_with_size(sk, rep, first, second, cmd, new, true)
}

fn apply_in_order_with_size(
    sk: &mut Sketch,
    rep: &SolveReport,
    first: &[Ent],
    second: Ent,
    cmd: &str,
    new: &[String],
    keep_size_first: bool,
) -> Result<()> {
    // An offset's curve that only this constraint asks to move goes with its source (#45177).
    let mut freed = (!sk.offsets.is_empty()).then(|| rep.clone());
    if let Some(report) = &mut freed {
        sk.free_offsets_for(new, report)?;
    }
    let rep = freed.as_ref().unwrap_or(rep);
    let second_locked = ent_locked(sk, rep, second);
    // (held geometry, temporary size constraints) to try in turn.
    let mut tries: Vec<(Hold, Vec<ConstraintKind>)> = Vec::new();
    let mut add_tries = |sized: Hold, free_size: Hold, mover: Ent| {
        let mut pair = [(sized, keep_size(sk, mover)), (free_size, Vec::new())];
        if !keep_size_first {
            pair.reverse();
        }
        tries.extend(pair);
    };
    let mut ordered = |stay: &[Ent], mover: Ent| {
        let free_size = hold_of(sk, stay, true);
        let mut h = free_size.clone();
        h.radii.extend(hold_of(sk, &[mover], true).radii);
        add_tries(h.clone(), free_size, mover);
        // An end point the two share may slide (a line tangent to an arc it ends on, whose
        // centre is pinned, has to turn about its other end).
        let shared = hold_of(sk, &[mover], false).points;
        if h.points.iter().any(|p| shared.contains(p)) {
            h.points.retain(|p| !shared.contains(p));
            add_tries(h.clone(), h, mover);
        }
    };
    if !second_locked {
        ordered(first, second);
    }
    // Each first entity that can move may (a free symmetry line between two fixed lines, #1796),
    // even when another of them can't.
    for f in first.iter().filter(|f| !ent_locked(sk, rep, **f)) {
        ordered(&[second], *f);
    }
    const TEMP: &str = "__keep_size";
    let held = |base: &Sketch, tries: &[(Hold, Vec<ConstraintKind>)]| {
        tries.iter().find_map(|(h, extra)| {
            let mut trial = base.clone();
            trial.constraints.extend(extra.iter().cloned().map(|kind| solidcraft_sketch::Constraint {
                id: TEMP.into(),
                kind,
                param: None,
                driven: false,
                driven_param: None,
                text: None,
                tolerance: None,
                role: Default::default(),
                count: None,
            }));
            let ok = solve_with(&mut trial, h, None, Analysis::StatusOnly, None).ok();
            trial.constraints.retain(|c| c.id != TEMP);
            // A supporting-line constraint may legitimately shorten a segment by a large
            // fraction when it projects almost side-on.
            let degenerate = if keep_size_first { collapsed(sk, &trial) } else { shrunk(sk, &trial).is_some() };
            (ok && !degenerate && !flung(sk, &trial)).then_some(trial)
        })
    };
    // Held where it is, a shape whose size is all dimensioned (a slot with its length) far
    // from where the new constraint puts it reads as turning its tangent caps over: shifted
    // there whole first, it only has to settle (#26218).
    if let Some(trial) = held(sk, &tries).or_else(|| shifted_whole(sk, new).and_then(|moved| held(&moved, &tries))) {
        *sk = trial;
        return Ok(());
    }
    // Both could move but holding either one leads nowhere: solve as usual. One movable first
    // entity is enough: a symmetry's axis never moves, and with a width fixed between the mirrored
    // sides neither side moves alone, but the two together slide onto the axis (#4030).
    let first_movable = first.iter().any(|f| !ent_locked(sk, rep, *f));
    let mut refused = None;
    if first_movable && !second_locked {
        let mut trial = sk.clone();
        if solve_with(&mut trial, &Hold::default(), None, Analysis::StatusOnly, None).ok() {
            if flung(sk, &trial) {
                refused = Some(bad(cmd, "that would throw points of the sketch far away: its constraints have no solution near the sketch as it is"));
            } else if let Some(curve) = shrunk(sk, &trial) {
                let why = collinear_refusal(sk, new, None);
                refused = Some(bad(cmd, why.unwrap_or_else(|| shrink_message(&trial, &curve))));
            } else {
                *sk = trial;
                return Ok(());
            }
        }
    }
    // From where it was drawn, a line or circle made tangent to a free-form curve can settle at a
    // near miss though it touches the curve elsewhere: solved again from places along the curve
    // (#40754). Everything that keeps its size comes before anything that changes it.
    if let Some((curve, mover)) = tangent_to_freeform(sk, new) {
        let starts = touch_seeds(sk, rep, curve, mover);
        let touches = |trial: &Sketch| !meets_end_at_an_angle(trial, curve, mover);
        let found = tries.iter().find_map(|one| starts.iter().find_map(|start| held(start, std::slice::from_ref(one)).filter(touches)));
        if let Some(trial) = found {
            *sk = trial;
            return Ok(());
        }
    }
    if let Some(refused) = refused {
        return Err(refused);
    }
    // Neither holding one side nor a plain solve places it. Name the constraints the new one
    // conflicts with (the sketch may well have free degrees of freedom: the conflict is with
    // its own constraints, not the entities being fixed or fully constrained, #9735). The
    // violated solve names only what it gave up on; the conflict is the sketch's own set of
    // constraints that leaves the new one unsatisfiable.
    let conflicts: Vec<String> = sk
        .constraints
        .iter()
        .position(|c| new.contains(&c.id))
        .map(|ci| solidcraft_sketch::determined_by(sk, ci))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|k| sk.constraints.get(k))
        .filter(|c| !new.contains(&c.id))
        .map(|c| c.id.clone())
        .collect();
    let conflicts = if conflicts.is_empty() { conflict_probe(sk, new) } else { conflicts };
    let conflicts = if conflicts.is_empty() { direction_conflicts(sk, new) } else { conflicts };
    if let Some(why) = collinear_refusal(sk, new, Some(&conflicts)) {
        return Err(bad(cmd, why));
    }
    if !conflicts.is_empty() {
        return Err(bad(cmd, format!("that conflicts with the sketch: it conflicts with {}", names_of(sk, &conflicts))));
    }
    if cmd == "sketch.constraint.tangent"
        && let ([Ent::Curve(a)], Ent::Curve(b)) = (first, second)
        && let Some(spline) = spline_needing_tangent_handles(sk, rep, *a, b).or_else(|| spline_needing_tangent_handles(sk, rep, b, *a))
    {
        return Err(bad(cmd, solidcraft_ui_text::format_with_shared_english("sketch.tangent_handles_needed", &[("spline", spline)])));
    }
    Err(bad(cmd, "that conflicts with the sketch: neither entity can move to satisfy it (they are fixed or fully constrained)"))
}

/// Constraints `ids` named for a refusal (see [`named`]), comma-separated.
fn names_of(sk: &Sketch, ids: &[String]) -> String {
    let names: Vec<String> = ids.iter().map(|id| sk.constraints.iter().find(|c| &c.id == id).map_or_else(|| id.clone(), |c| named(sk, c))).collect();
    names.join(", ")
}

/// Why the just-added Collinear (one of `new`) is refused, in plain words before the constraints
/// it conflicts with (#36002): "`l1` and `l2` cannot lie on one line while `l1` is horizontal,
/// `l2` is vertical and they meet at a corner". Constraints that hold the two lines square to each
/// other rule it out by themselves and are the ones named, else `conflicts` (probed for when not
/// given). `None` for another kind of constraint, or when nothing can be named.
fn collinear_refusal(sk: &Sketch, new: &[String], conflicts: Option<&[String]>) -> Option<String> {
    let (a, b) = sk.constraints.iter().filter(|c| new.contains(&c.id)).find_map(|c| match c.kind {
        ConstraintKind::Collinear { a, b } => Some((a, b)),
        _ => None,
    })?;
    let held = |f: &dyn Fn(&ConstraintKind) -> bool| sk.constraints.iter().find(|c| !c.driven && f(&c.kind)).map(|c| c.id.clone());
    let level = |x: usize| held(&|k| matches!(k, ConstraintKind::Horizontal { l } if *l == x));
    let plumb = |x: usize| held(&|k| matches!(k, ConstraintKind::Vertical { l } if *l == x));
    let square = held(&|k| matches!(k, ConstraintKind::Perpendicular { a: x, b: y } if (*x, *y) == (a, b) || (*x, *y) == (b, a)));
    let ids = match (square, level(a).zip(plumb(b)).or_else(|| plumb(a).zip(level(b)))) {
        (Some(id), _) => vec![id],
        (None, Some((x, y))) => vec![x, y],
        (None, None) => conflicts.map_or_else(|| conflict_probe(sk, new), <[String]>::to_vec),
    };
    if ids.is_empty() {
        return None;
    }
    let (line_a, line_b) = (sk.curves.get(a)?, sk.curves.get(b)?);
    let mut reasons: Vec<String> = Vec::new();
    for c in ids.iter().filter_map(|id| sk.constraints.iter().find(|c| &c.id == id)) {
        if let Some(reason) = in_plain_words(sk, &c.kind)
            && !reasons.contains(&reason)
        {
            reasons.push(reason);
        }
    }
    reasons.extend([line_a, line_b].into_iter().filter(|c| c.fixed && c.link.is_none()).map(|c| format!("`{}` is fixed", c.id)));
    let ends = line_b.kind.point_ids();
    if line_a.kind.point_ids().iter().any(|p| ends.contains(p)) {
        reasons.push("they meet at a corner".into());
    }
    let why = match reasons.split_last() {
        None => "the sketch holds them apart".to_string(),
        Some((one, [])) => one.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    };
    Some(format!(
        "that conflicts with the sketch: `{}` and `{}` cannot lie on one line while {why}; it conflicts with {}",
        line_a.id,
        line_b.id,
        names_of(sk, &ids)
    ))
}

/// What a constraint does to its entities, for a sentence: "`l1` is horizontal". `None` for the
/// kinds with no short wording, which a refusal still names by type.
fn in_plain_words(sk: &Sketch, kind: &ConstraintKind) -> Option<String> {
    let point = |p: usize| sk.points.get(p).map(|p| format!("`{}`", p.id));
    let curve = |c: usize| sk.curves.get(c).map(|c| format!("`{}`", c.id));
    Some(match *kind {
        ConstraintKind::Horizontal { l } => format!("{} is horizontal", curve(l)?),
        ConstraintKind::Vertical { l } => format!("{} is vertical", curve(l)?),
        ConstraintKind::Parallel { a, b } => format!("{} and {} are parallel", curve(a)?, curve(b)?),
        ConstraintKind::Perpendicular { a, b } => format!("{} and {} are perpendicular", curve(a)?, curve(b)?),
        ConstraintKind::Coincident { p, q } => format!("{} and {} are joined", point(p)?, point(q)?),
        ConstraintKind::PointOnCurve { p, c } => format!("{} is held on {}", point(p)?, curve(c)?),
        ConstraintKind::Fix { p } => format!("{} is fixed", point(p)?),
        ConstraintKind::Angle { a, b, .. } => format!("the angle between {} and {} is dimensioned", curve(a)?, curve(b)?),
        ConstraintKind::LineAngle { l, .. } => format!("the angle of {} is dimensioned", curve(l)?),
        ConstraintKind::PointLineDistance { p, l, .. } => format!("the distance from {} to {} is dimensioned", point(p)?, curve(l)?),
        _ => return None,
    })
}

/// A two-point fit spline with both ends held cannot turn to meet a projected line.
fn spline_needing_tangent_handles<'a>(sk: &'a Sketch, rep: &SolveReport, spline: usize, line: usize) -> Option<&'a str> {
    let curve = sk.curves.get(spline)?;
    let CurveKind::Spline { pts, .. } = &curve.kind else { return None };
    if pts.len() != 2 || !pts.iter().all(|p| ent_locked(sk, rep, Ent::Point(*p))) || curve.fixed {
        return None;
    }
    (sk.is_linked_curve(line)
        && matches!(sk.curves.get(line)?.kind, CurveKind::Line { .. })
        && sk.group_refusal(&curve.id).is_none()
        && sk.spline_handle_preview(spline).is_some())
    .then_some(curve.id.as_str())
}

/// One constraint named for a refusal: its id and, in brackets, the name of its type and the
/// entities it holds — "k4 (Vertical on `br.start` and `B.center`)". A list of bare ids left
/// people to work out for themselves which constraint was in the way, and a Tangent refused
/// against nine of them read as a bug in Tangent itself (#18474).
///
/// The name is [`ConstraintKind::name`], the one the glyphs, the sketch report and
/// `sketch.glyphs` already show, so the person can find the constraint on screen. The ids are
/// backticked, as ids in prose are elsewhere, so an id that reads like message text stays one
/// unit: a sketch read from a file may carry any id at all.
pub(super) fn named(sk: &Sketch, c: &solidcraft_sketch::Constraint) -> String {
    let (points, curves) = c.kind.indices();
    let mut held: Vec<&str> = points
        .iter()
        .filter_map(|i| sk.points.get(*i).map(|p| p.id.as_str()))
        .chain(curves.iter().filter_map(|i| sk.curves.get(*i).map(|c| c.id.as_str())))
        .collect();
    // An offset dimension holds the curve it drives by id rather than by index, so `indices`
    // reports none for it.
    if let ConstraintKind::OffsetDistance { output, .. } = &c.kind {
        held.push(output);
    }
    let name = c.kind.name();
    let quoted = |ids: &[&str]| ids.iter().map(|id| format!("`{id}`")).collect::<Vec<_>>().join(", ");
    match held.split_last() {
        None => format!("{} ({name})", c.id),
        Some((last, [])) => format!("{} ({name} on `{last}`)", c.id),
        Some((last, rest)) => format!("{} ({name} on {} and `{last}`)", c.id, quoted(rest)),
    }
}

/// The sketch with the free geometry joined to the point of a just-added MidPoint (one of
/// `new`) moved as one piece, so that the point is at the line's middle: `None` when no new
/// constraint is a MidPoint on a line, the point is there already, or the piece holds a point
/// that can't move (fixed, projected, or pinned by a constraint).
fn shifted_whole(sk: &Sketch, new: &[String]) -> Option<Sketch> {
    let (q, delta) = sk.constraints.iter().filter(|c| new.contains(&c.id)).find_map(|c| match c.kind {
        ConstraintKind::Midpoint { p, l } => {
            let (a, b) = line_pts(sk, l)?;
            let (at, to) = (sk.point(p)?, (a + b) * 0.5);
            let delta = to - at;
            (delta.x.is_finite() && delta.y.is_finite() && at.dist(to) > 1e-9).then_some((p, delta))
        }
        _ => None,
    })?;
    let piece = joined_to(sk, q, new);
    let locked = sk.locked_points();
    if piece.iter().any(|i| locked.get(*i).copied().unwrap_or(true)) {
        return None;
    }
    let mut moved = sk.clone();
    for i in piece {
        if let Some(pt) = moved.points.get_mut(i) {
            pt.pos += delta;
        }
    }
    Some(moved)
}

/// The free-form curve, then the line, circle or arc, of a just-added Tangent (one of `new`) between two
/// such curves.
fn tangent_to_freeform(sk: &Sketch, new: &[String]) -> Option<(usize, usize)> {
    let freeform = |c: usize| sk.curves.get(c).is_some_and(|c| c.kind.is_freeform());
    sk.constraints.iter().filter(|c| new.contains(&c.id)).find_map(|c| match c.kind {
        ConstraintKind::Tangent { a, b } if freeform(a) != freeform(b) => Some(if freeform(a) { (a, b) } else { (b, a) }),
        _ => None,
    })
}

/// The sketch with line, circle or arc `mover` moved to places along free-form curve `curve`, the
/// nearest to where it is first: starts for a solve that finds no touch from there. Empty when it
/// can't move.
fn touch_seeds(sk: &Sketch, rep: &SolveReport, curve: usize, mover: usize) -> Vec<Sketch> {
    let locked = |p: usize| ent_locked(sk, rep, Ent::Point(p));
    let along = sk.polyline(curve);
    match sk.curves.get(mover).map(|c| &c.kind) {
        Some(&CurveKind::Line { a, b }) => {
            let Some((p0, p1)) = line_pts(sk, mover) else { return Vec::new() };
            let pin = if locked(a) { Some(p0) } else { locked(b).then_some(p1) };
            let mut placed: Vec<(f64, Sketch)> = line_starts(&along, pin)
                .into_iter()
                .filter_map(|(on, direction)| {
                    let trial = line_put_on(sk, rep, mover, &Hold::default(), on, direction)?;
                    let (p, q) = line_pts(&trial, mover)?;
                    Some((seed_distance(p, q, p0, p1), trial))
                })
                .collect();
            placed.sort_by(|(left, _), (right, _)| left.total_cmp(right));
            placed.into_iter().map(|(_, trial)| trial).collect()
        }
        Some(kind @ (&CurveKind::Circle { c, .. } | &CurveKind::Arc { c, .. })) if !locked(c) => {
            let (Some(centre), Some(radius)) = (sk.center(mover), sk.radius(mover)) else { return Vec::new() };
            let moving: Vec<usize> = kind.point_ids().into_iter().filter(|p| !locked(*p)).collect();
            let moved_to = |to: Vec2| {
                let mut trial = sk.clone();
                for p in &moving {
                    if let Some(pt) = trial.points.get_mut(*p) {
                        pt.pos += to - centre;
                    }
                }
                trial
            };
            round_starts(&along, centre, radius).into_iter().map(moved_to).collect()
        }
        _ => Vec::new(),
    }
}

/// The points joined to point `q` through curves and the constraints other than `new`
/// (`q` among them).
fn joined_to(sk: &Sketch, q: usize, new: &[String]) -> Vec<usize> {
    // Each curve's points, and each constraint's points and curves' points, as one link.
    let curve_points = |c: usize| sk.curves.get(c).map(|c| c.kind.point_ids()).unwrap_or_default();
    let mut links: Vec<Vec<usize>> = (0..sk.curves.len()).map(curve_points).collect();
    for c in sk.constraints.iter().filter(|c| !new.contains(&c.id)) {
        let found = std::cell::RefCell::new(Vec::new());
        c.kind.clone().remap(
            &|p| {
                found.borrow_mut().push(p);
                Some(p)
            },
            &|l| {
                found.borrow_mut().extend(curve_points(l));
                Some(l)
            },
        );
        links.push(found.into_inner());
    }
    let mut of_point = vec![Vec::new(); sk.points.len()];
    for (k, link) in links.iter().enumerate() {
        for p in link {
            if let Some(ks) = of_point.get_mut(*p) {
                ks.push(k);
            }
        }
    }
    let mut seen = vec![false; sk.points.len()];
    let mut stack = vec![q];
    let mut out = Vec::new();
    while let Some(p) = stack.pop() {
        match seen.get_mut(p) {
            Some(s) if !*s => *s = true,
            _ => continue,
        }
        out.push(p);
        for link in of_point.get(p).into_iter().flatten().filter_map(|k| links.get(*k)) {
            stack.extend(link.iter().copied());
        }
    }
    out
}

/// A sketch this large is not probed constraint by constraint for a conflict message.
const CONFLICT_PROBE_MAX: usize = 64;

/// Whether a probed sketch solves without collapsing or flinging anything.
fn probe_holds(s: &Sketch) -> bool {
    let mut t = s.clone();
    let rep = solve_with(&mut t, &Hold::default(), None, Analysis::StatusOnly, None);
    rep.ok() && shrunk(s, &t).is_none() && !flung(s, &t)
}

/// The sketch's own constraints (ids, in creation order) that keep the just-added constraints
/// `new` unsatisfiable: each constraint whose removal lets the sketch solve again is dropped,
/// so what is left is a set the new constraint genuinely conflicts with (a constraint the
/// failure does not need is not named). A solve that collapses or flings the sketch is not a
/// solution. Empty when the sketch is too large to probe, already solves, or fails whatever
/// the sketch's own constraints — the new one asks the impossible of the geometry itself.
pub(crate) fn conflict_probe(sk: &Sketch, new: &[String]) -> Vec<String> {
    let is_new = |c: &solidcraft_sketch::Constraint| new.contains(&c.id);
    if sk.constraints.len() > CONFLICT_PROBE_MAX || probe_holds(sk) {
        return Vec::new();
    }
    let mut keep: std::collections::HashSet<String> = sk.constraints.iter().filter(|c| !is_new(c)).map(|c| c.id.clone()).collect();
    for id in sk.constraints.iter().filter(|c| !is_new(c)).map(|c| c.id.clone()).collect::<Vec<_>>() {
        if !keep.contains(&id) {
            continue;
        }
        let mut t = sk.clone();
        t.constraints.retain(|c| is_new(c) || (c.id != id && keep.contains(&c.id)));
        if !probe_holds(&t) {
            keep.remove(&id);
        }
    }
    sk.constraints.iter().filter(|c| keep.contains(&c.id)).map(|c| c.id.clone()).collect()
}

/// What keeps the geometry of the conflict of the constraints `conflict` (ids) in its place, in
/// words to put after a refusal's list of them: [`joined_in_conflict`], then [`fixed_in_conflict`].
pub(crate) fn held_in_conflict(sk: &Sketch, conflict: &[String]) -> String {
    format!("{}{}", joined_in_conflict(sk, conflict), fixed_in_conflict(sk, conflict))
}

/// The constraints among `conflict` (ids) that join a point to the sketch origin or to projected
/// geometry, neither of which can move, in words to put after a refusal's list. A corner snapped
/// there while drawing is held by a Coincident the person never asked for by name, and the ids
/// alone do not say which of them that is (#17289). Empty when there is none, or too many
/// constraints to be a set worth reading.
fn joined_in_conflict(sk: &Sketch, conflict: &[String]) -> String {
    if conflict.len() > CONFLICT_PROBE_MAX {
        return String::new();
    }
    let still = sk.fixed_points();
    let origin = sk.point_index("origin");
    // A point that cannot move, as the sentence calls it: a point fixed some other way is no join.
    let anchor = |i: usize| {
        let p = sk.points.get(i).filter(|_| still.get(i) == Some(&true))?;
        if origin == Some(i) { Some("the sketch origin".to_string()) } else { p.link.as_ref().map(|_| format!("projected `{}`", p.id)) }
    };
    let id = |i: usize| sk.points.get(i).map(|p| format!("`{}`", p.id));
    let joins: Vec<String> = sk
        .constraints
        .iter()
        .filter(|c| conflict.contains(&c.id))
        .filter_map(|c| {
            let (point, to) = match c.kind {
                ConstraintKind::Coincident { p, q } => match (anchor(p), anchor(q)) {
                    (None, Some(to)) => (id(p)?, to),
                    (Some(to), None) => (id(q)?, to),
                    _ => return None,
                },
                ConstraintKind::PointOnCurve { p, c } if anchor(p).is_none() && sk.is_linked_curve(c) => {
                    (id(p)?, format!("projected `{}`", sk.curves.get(c)?.id))
                }
                _ => return None,
            };
            Some(format!("{} joins {point} to {to}", c.id))
        })
        .collect();
    match joins.split_last() {
        None => String::new(),
        Some((one, [])) => format!("; {one}, which cannot move: delete it to free the point"),
        Some((last, rest)) => format!("; {} and {last}, which cannot move: delete one of them to free its point", rest.join(", ")),
    }
}

/// For a value change that the sketch refuses: when the conflicting constraints `conflict`
/// hold other driving dimensions than the changed ones (`changed`), a sentence that names their
/// parameters and says what to do (#34270). Two lengths joined by vertical lines hold one size:
/// changing `d1` alone is refused because `d2` already sets it. `expr_of` gives a parameter's
/// expression: a dimension driven by another parameter (`d1 = A`) is shown with it, as
/// "`d1` (`A`)", since that is the name the person changed. `None` when no other driving
/// dimension takes part, or a changed one has no parameter to name. `before` holds the
/// dimensions' values from before the change, by constraint id: the hint to set one to the
/// other is given only when that keeps them as they were and the sketch solves with it (#34371
/// review): two equal lengths up to a fixed line or a projected edge add up to its distance, so
/// setting one to the other is refused again.
pub(crate) fn dimensions_holding(
    sk: &Sketch,
    changed: &[String],
    conflict: &[String],
    before: &std::collections::BTreeMap<String, f64>,
    expr_of: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let is_name = |e: &str| e.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_') && e.chars().all(|c| c.is_alphanumeric() || c == '_');
    // (the dimension's own parameter, the label the message shows)
    let param = |c: &solidcraft_sketch::Constraint| {
        let p = c.param.as_deref().filter(|_| !c.driven)?;
        let label = match expr_of(p).map(|e| e.trim().to_string()) {
            Some(e) if e != p && is_name(&e) => format!("`{p}` (`{e}`)"),
            _ => format!("`{p}`"),
        };
        Some((format!("`{p}`"), label, std::mem::discriminant(&c.kind), c.id.clone()))
    };
    type Named = (String, String, std::mem::Discriminant<solidcraft_sketch::ConstraintKind>, String);
    let mut own: Vec<Named> = Vec::new();
    let mut others: Vec<Named> = Vec::new();
    for c in &sk.constraints {
        let Some(p) = param(c) else { continue };
        let list = if changed.contains(&c.id) {
            &mut own
        } else if conflict.contains(&c.id) {
            &mut others
        } else {
            continue;
        };
        if !list.iter().any(|q| q.0 == p.0) {
            list.push(p);
        }
    }
    if own.is_empty() || others.is_empty() {
        return None;
    }
    let and = |names: &[Named]| {
        let labels: Vec<&str> = names.iter().map(|(_, l, _, _)| l.as_str()).collect();
        match labels.split_last() {
            Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
            _ => labels.concat(),
        }
    };
    // Equal values keep the two in step only when both measure the same kind of size and were
    // equal before the change: a diameter held by a radius needs twice it, and a half length
    // held by a whole one, or an angle of 120 held by one of 60, is refused again when set
    // to it.
    let was_equal = |a: &str, b: &str| match (before.get(a), before.get(b)) {
        (Some(x), Some(y)) => (x - y).abs() <= 1e-9 * x.abs().max(y.abs()).max(1.0),
        _ => false,
    };
    // Advice is tried before it is given: the sketch must solve with the other at the new value.
    let solves_equal = |a: &str, b: &str| {
        let mut t = sk.clone();
        let Some(v) = t.constraints.iter().find(|c| c.id == a).and_then(|c| c.kind.value()) else { return false };
        let Some(other) = t.constraints.iter_mut().find(|c| c.id == b) else { return false };
        other.kind.set_value(v);
        probe_holds(&t)
    };
    let keep_equal = match (own.as_slice(), others.as_slice()) {
        ([(a, _, ka, ia)], [(b, _, kb, ib)]) if ka == kb && was_equal(ia, ib) && solves_equal(ia, ib) => {
            format!(" (set {b} to the expression {a} to keep them equal)")
        }
        _ => String::new(),
    };
    // With several changed dimensions, not each need be held by the others: say only that the
    // change meets them.
    let held = if own.len() == 1 {
        format!("{} is already set by {}", and(&own), and(&others))
    } else {
        format!("changing {} conflicts with {}", and(&own), and(&others))
    };
    Some(format!(
        "{held} through the other constraints listed; change {} as well{keep_equal}, or make one of these dimensions driven (reference)",
        and(&others),
    ))
}

/// The fixed curves that take part in the conflict of the constraints `conflict` (ids), in words
/// to put after a refusal's list of constraints: Fix on a curve is a flag, not a constraint, so
/// that list cannot name it (#36177). A fixed curve the conflict does not need is dropped, as
/// [`conflict_probe`] drops constraints. Empty when none takes part or there are too many to probe.
fn fixed_in_conflict(sk: &Sketch, conflict: &[String]) -> String {
    // Projected geometry stays with its source: Fix/Unfix does not release it.
    let fixed: Vec<usize> = sk.curves.iter().enumerate().filter(|(_, c)| c.fixed && c.link.is_none()).map(|(i, _)| i).collect();
    if fixed.is_empty() || fixed.len() > CONFLICT_PROBE_MAX || conflict.len() > CONFLICT_PROBE_MAX {
        return String::new();
    }
    let mut t = sk.clone();
    t.constraints.retain(|c| conflict.contains(&c.id));
    if probe_holds(&t) {
        return String::new();
    }
    let mut held: Vec<String> = Vec::new();
    for i in fixed {
        let release = |t: &mut Sketch, fixed: bool| {
            if let Some(c) = t.curves.get_mut(i) {
                c.fixed = fixed;
            }
        };
        release(&mut t, false);
        if probe_holds(&t) {
            release(&mut t, true);
            held.extend(sk.curves.get(i).map(|c| format!("`{}` ({})", c.id, super::sketch_modify::kind_name(c))));
        }
    }
    match held.split_last() {
        None => String::new(),
        Some((one, [])) => format!("; {one} is fixed, so it cannot move: Fix/Unfix releases it"),
        Some((last, rest)) => format!("; {} and {last} are fixed, so they cannot move: Fix/Unfix releases them", rest.join(", ")),
    }
}

/// The existing direction constraints (horizontal, vertical, angle, parallel …) that read one
/// of the two lines of a just-added Parallel or Perpendicular: the solver cannot turn a line
/// off a direction another constraint already fixed (and reads no gradient to turn with at a
/// line pair already at the forbidden angle), so those constraints are what it conflicts with.
/// Empty for any other kind of new constraint.
fn direction_conflicts(sk: &Sketch, new: &[String]) -> Vec<String> {
    let pair = sk.constraints.iter().find(|c| new.contains(&c.id)).and_then(|c| match c.kind {
        ConstraintKind::Parallel { a, b } | ConstraintKind::Perpendicular { a, b } => Some((a, b)),
        _ => None,
    });
    let Some((a, b)) = pair else { return Vec::new() };
    sk.constraints
        .iter()
        .filter(|c| !new.contains(&c.id))
        .filter(|c| {
            matches!(c.kind,
                ConstraintKind::Horizontal { l } | ConstraintKind::Vertical { l } | ConstraintKind::LineAngle { l, .. }
                    if l == a || l == b
            ) || matches!(c.kind,
                ConstraintKind::Parallel { a: x, b: y } | ConstraintKind::Perpendicular { a: x, b: y } | ConstraintKind::Collinear { a: x, b: y } | ConstraintKind::Angle { a: x, b: y, .. }
                    if x == a || x == b || y == a || y == b
            )
        })
        .map(|c| c.id.clone())
        .collect()
}

/// Degrees of freedom of a sketch as it is.
pub(super) fn dof_now(sk: &Sketch) -> usize {
    freedom_now(sk).dof
}

/// The solve report of a sketch as it is, with its freedoms counted: what [`redundancy`] compares
/// an edit with.
pub(super) fn freedom_now(sk: &Sketch) -> SolveReport {
    solve_with(&mut sk.clone(), &Hold::default(), None, Analysis::Freedom, None)
}

/// A constraint just added that removes no degree of freedom (`before` → the edit's `info`) is
/// redundant or a conflict. Redundant when it held where the sketch was before it was added
/// (`residual`, see [`solidcraft_sketch::constraint_residual`]): what it asks for is already
/// implied by other constraints, and the solver satisfies it with them. Returns the
/// constraints that determine it (as "id (Name)"), or `None` when it removes a degree of
/// freedom. A conflict is refused; the caller's edit is rolled back by returning the error.
pub(super) fn redundancy(
    s: &Session,
    p: &Value,
    cmd: &str,
    before: Option<SolveReport>,
    info: &Value,
    residual: Option<f64>,
    cid: &str,
) -> Result<Option<Vec<String>>> {
    // The planar sketch's freedoms, as `before` counts them (not its 3D curves', #10608).
    let after = info.get("planar_dof").or_else(|| info.get("dof")).and_then(Value::as_u64).map(|d| d as usize);
    let (Some(b), Some(a)) = (before, after) else { return Ok(None) };
    if a < b.dof || dof_without(s, p, cmd, cid).is_some_and(|b| a < b) || firms_a_touch(s, p, cmd, &b) {
        return Ok(None);
    }
    if !residual.is_some_and(|r| r <= solidcraft_sketch::CONSISTENT) {
        return Err(bad(cmd, "that would over-constrain the sketch (it conflicts with what the other constraints already determine)"));
    }
    Ok(Some(determined_by(s, p, cmd, cid)))
}

/// The planar freedoms the target sketch has without constraint `cid`, when it has an offset with
/// free ends: the edit that added `cid` may have freed them (#6611), and a count from before the
/// edit lacks their freedoms.
fn dof_without(s: &Session, p: &Value, cmd: &str, cid: &str) -> Option<usize> {
    let mut sk = sketch_store::read_for_command(s, p, cmd).ok().filter(|sk| sk.offsets.iter().any(|o| o.free_ends))?;
    sk.constraints.retain(|c| c.id != cid);
    Some(dof_now(&sk))
}

/// Whether the target sketch now holds firmly what it held only by a touch `before` the edit: the
/// tangent at a line's end that just touches a circle takes away no degree of freedom, but without
/// it the end drifts along the circle when a size changes (#43692). A constraint that was there
/// already changes nothing.
fn firms_a_touch(s: &Session, p: &Value, cmd: &str, before: &SolveReport) -> bool {
    if before.touching == 0 {
        return false;
    }
    sketch_store::read_for_command(s, p, cmd).is_ok_and(|sk| {
        let now = freedom_now(&sk);
        now.ok() && now.unheld() < before.unheld()
    })
}

/// The constraints that already determine constraint `cid` of the target sketch, as
/// "id (Name)".
fn determined_by(s: &Session, p: &Value, cmd: &str, cid: &str) -> Vec<String> {
    let Ok(sk) = sketch_store::read_for_command(s, p, cmd) else { return Vec::new() };
    let Some(ci) = sk.constraints.iter().position(|c| c.id == cid) else { return Vec::new() };
    solidcraft_sketch::determined_by(&sk, ci)
        .into_iter()
        .filter_map(|k| sk.constraints.get(k))
        .map(|c| format!("{} ({})", c.id, c.kind.name()))
        .collect()
}

/// "k3 (Vertical), k9 (Vertical)", or "other constraints" when they are not known.
pub(super) fn listed(by: &[String]) -> String {
    if by.is_empty() { "other constraints".to_string() } else { by.join(", ") }
}

/// A redundant constraint is kept (and shown as redundant) unless the caller asked for
/// `if_redundant: "refuse"` (drawing-time inferences, which only add what is not already there).
pub(super) fn keep_redundant(p: &Value, cmd: &str, by: &[String]) -> Result<()> {
    if str_(p, "if_redundant").is_some_and(|m| m.eq_ignore_ascii_case("refuse")) {
        return Err(bad(cmd, format!("that would over-constrain the sketch (it is already determined by {})", listed(by))));
    }
    Ok(())
}

/// The residual of the constraint `id` where the sketch is now (see
/// [`solidcraft_sketch::constraint_residual`]).
pub(super) fn residual_of(sk: &Sketch, id: &str) -> Option<f64> {
    sk.constraints.iter().position(|c| c.id == id).and_then(|ci| solidcraft_sketch::constraint_residual(sk, ci))
}

/// The point already tied to the middle of line `l`, including one created by drawing.
/// Coincident coordinates alone are not enough: the Midpoint relationship must exist.
fn existing_midpoint(sk: &Sketch, l: usize) -> Option<usize> {
    sk.constraints.iter().find_map(|c| match c.kind {
        ConstraintKind::Midpoint { p, l: line } if line == l && !c.driven => Some(p),
        _ => None,
    })
}

/// Temporary pick intent. Saved sketches use ordinary points and constraints only.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AlignmentTarget {
    Point(usize),
    Midpoint(usize),
}

impl AlignmentTarget {
    fn materialize(self, sk: &mut Sketch, cmd: &str) -> Result<usize> {
        match self {
            Self::Point(p) => Ok(p),
            Self::Midpoint(l) => {
                if let Some(p) = existing_midpoint(sk, l) {
                    return Ok(p);
                }
                let (a, b) = line_pts(sk, l).ok_or_else(|| bad(cmd, "a midpoint reference needs a line"))?;
                let p = sk.add_point((a + b) * 0.5, None)?;
                add_c(sk, ConstraintKind::Midpoint { p, l })?;
                Ok(p)
            }
        }
    }
}

fn c_horizontal_vertical(s: &mut Session, p: &Value) -> Result<Value> {
    let mode = str_(p, "mode").map(str::to_ascii_lowercase);
    let forced = match mode.as_deref() {
        Some("horizontal") => Some(true),
        Some("vertical") => Some(false),
        _ => None,
    };
    align_axes(s, p, "sketch.constraint.horizontal_vertical", forced)
}

/// Horizontal on its own, whichever way the line or the points run now.
fn c_horizontal(s: &mut Session, p: &Value) -> Result<Value> {
    align_axes(s, p, "sketch.constraint.horizontal", Some(true))
}

/// Vertical on its own, whichever way the line or the points run now.
fn c_vertical(s: &mut Session, p: &Value) -> Result<Value> {
    align_axes(s, p, "sketch.constraint.vertical", Some(false))
}

/// Resolve an alignment intent without changing the sketch.
fn alignment_target(sk: &Sketch, v: &Value, cmd: &str) -> Result<AlignmentTarget> {
    if let Some(line) = v.get("midpoint") {
        let l = curve_ref(sk, Some(line), cmd, "midpoint")?;
        if !matches!(sk.curves.get(l).map(|c| &c.kind), Some(CurveKind::Line { .. })) {
            return Err(bad(cmd, "a midpoint reference needs a line"));
        }
        Ok(AlignmentTarget::Midpoint(l))
    } else {
        Ok(AlignmentTarget::Point(point_ref(sk, Some(v), cmd, "points")?))
    }
}

/// A single command owns the entire list: failure of any pair rolls back every pair,
/// including projected operands and newly materialized midpoints (Session::execute).
fn align_axes(s: &mut Session, p: &Value, cmd: &'static str, mut horizontal: Option<bool>) -> Result<Value> {
    if p.get("points").and_then(Value::as_array).is_some_and(|pts| !(2..=200).contains(&pts.len())) {
        return Err(bad(cmd, "`points` needs 2 to 200 distinct point references"));
    }
    let p = &super::sketch_project::project_operand_array(s, p, cmd, "points", true)?;
    let mut constraints = Vec::new();
    let made = if let Some(points) = p.get("points").and_then(Value::as_array).filter(|points| points.len() > 2) {
        let sk = sketch_store::read_for_command(s, p, cmd)?;
        let mut targets = Vec::with_capacity(points.len());
        for point in points {
            let target = match alignment_target(&sk, point, cmd)? {
                AlignmentTarget::Midpoint(l) => existing_midpoint(&sk, l).map(AlignmentTarget::Point).unwrap_or(AlignmentTarget::Midpoint(l)),
                target => target,
            };
            if targets.contains(&target) {
                return Err(bad(cmd, "alignment needs distinct points"));
            }
            targets.push(target);
        }
        let Some((first, rest)) = points.split_first() else { return Err(bad(cmd, "missing first point")) };
        let mut first_made: Option<Constrained> = None;
        for point in rest {
            let mut pair = (*p).clone();
            pair["points"] = json!([first, point]);
            let made = align_axis(s, &pair, cmd, &mut horizontal)?;
            constraints.push(made.constraint.clone());
            if let Some(first) = &mut first_made {
                first.sketch = made.sketch;
            } else {
                first_made = Some(made);
            }
        }
        first_made.ok_or_else(|| bad(cmd, "missing alignment points"))?
    } else {
        align_axis(s, p, cmd, &mut horizontal)?
    };
    reply(cmd, AxisAlignResult { made, constraints, param_warnings: Vec::new() })
}

/// A line made horizontal or vertical, or two points made level or plumb. An inferred axis
/// is retained for the rest of a multi-point call, even when its first pair has moved.
fn align_axis(s: &mut Session, p: &Value, cmd: &'static str, horizontal: &mut Option<bool>) -> Result<Constrained> {
    constrain(s, p, cmd, |sk| {
        if let Some(pts) = p.get("points").and_then(Value::as_array) {
            if pts.len() != 2 {
                return Err(bad(cmd, "`points` needs exactly two point references"));
            }
            // Validate both intents before materializing either. Hover and a pending first
            // pick never change the sketch; this command accepts both in one undo step.
            let a = alignment_target(sk, pts.first().ok_or_else(|| bad(cmd, "missing first point"))?, cmd)?;
            let b = alignment_target(sk, pts.get(1).ok_or_else(|| bad(cmd, "missing second point"))?, cmd)?;
            if a == b {
                return Err(bad(cmd, "alignment needs two distinct point references"));
            }
            let a = a.materialize(sk, cmd)?;
            let b = b.materialize(sk, cmd)?;
            if a == b {
                return Err(bad(cmd, "alignment needs two distinct points"));
            }
            let d = sk.point(b).ok_or_else(|| bad(cmd, "invalid second point"))? - sk.point(a).ok_or_else(|| bad(cmd, "invalid first point"))?;
            let horiz = horizontal.unwrap_or(d.x.abs() >= d.y.abs());
            *horizontal = Some(horiz);
            return Ok(if horiz { ConstraintKind::HorizontalPoints { p: a, q: b } } else { ConstraintKind::VerticalPoints { p: a, q: b } });
        }
        let l = curve_ref(sk, p.get("line"), cmd, "line")?;
        let (a, b) = match sk.curves.get(l).map(|c| &c.kind) {
            Some(CurveKind::Line { a, b }) => (*a, *b),
            _ => return Err(bad(cmd, "`line` must be a line")),
        };
        let d = sk.point(b).unwrap_or_default() - sk.point(a).unwrap_or_default();
        let horiz = horizontal.unwrap_or(d.x.abs() >= d.y.abs());
        // A line running nearer the other way is turned to the way asked first, keeping its
        // length: the constraint alone moves one coordinate of each end, and would leave the
        // line its short extent (nothing, for an exactly vertical line made horizontal).
        // Horizontal and Vertical alone; the combined command keeps what it always did.
        let across = if horiz { d.y.abs() > d.x.abs() } else { d.x.abs() > d.y.abs() };
        if across && cmd != "sketch.constraint.horizontal_vertical" {
            turn_line(sk, a, b, horiz);
        }
        Ok(if horiz { ConstraintKind::Horizontal { l } } else { ConstraintKind::Vertical { l } })
    })
}

fn same_coincident_cluster(sk: &Sketch, a: usize, b: usize) -> bool {
    if a == b {
        return true;
    }
    let mut visited = vec![false; sk.points.len()];
    let mut queue = std::collections::VecDeque::from([a]);
    if let Some(slot) = visited.get_mut(a) {
        *slot = true;
    }
    while let Some(cur) = queue.pop_front() {
        for c in &sk.constraints {
            if let ConstraintKind::Coincident { p, q } = c.kind {
                let next = if p == cur {
                    Some(q)
                } else if q == cur {
                    Some(p)
                } else {
                    None
                };
                if let Some(n) = next {
                    if n == b {
                        return true;
                    }
                    if !visited.get(n).copied().unwrap_or(true) {
                        if let Some(slot) = visited.get_mut(n) {
                            *slot = true;
                        }
                        queue.push_back(n);
                    }
                }
            }
        }
    }
    false
}

/// Whether nothing holds the sketch point `p` where it is: not fixed, itself or with a curve it
/// belongs to, not projected, and with no Fix constraint on it.
fn point_free(sk: &Sketch, p: usize) -> bool {
    sk.points.get(p).is_some_and(|pt| !pt.fixed && pt.link.is_none() && pt.exprs.is_none())
        && !sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Fix { p: q } if q == p))
        && !sk.curves.iter().any(|c| c.fixed && c.kind.uses(p))
}

/// Turn the line from `a` to `b` to horizontal (`horizontal`) or vertical, keeping its length and
/// the way it ran along that axis: about its middle when both ends are free, about the end that
/// is held when one is. Two held ends are left where they are (the solve then says whether the
/// constraint can hold). Only the starting places change: the solve that follows still decides.
fn turn_line(sk: &mut Sketch, a: usize, b: usize, horizontal: bool) {
    let (Some(pa), Some(pb)) = (sk.point(a), sk.point(b)) else { return };
    let Some((new_a, new_b)) = solidcraft_sketch::turned_to_axis(pa, pb, horizontal, point_free(sk, a), point_free(sk, b)) else { return };
    for (p, at) in [(a, new_a), (b, new_b)] {
        if let Some(pt) = sk.points.get_mut(p) {
            pt.pos = at;
        }
    }
}

fn c_coincident(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.constraint.coincident";
    let p = &*super::sketch_3d::selected_points(s, p, cmd, &["a", "b"]);
    if let Some(reply) = super::sketch_3d::coincident_3d(s, p, cmd)? {
        return Ok(reply);
    }
    let p = &super::sketch_project::project_operands(s, p, cmd, &["a", "b"])?;
    // Already tied (e.g. connected when it was drawn there): nothing to add.
    let sk = sketch_store::read_for_command(s, p, cmd)?;
    if let Some((a, b)) = two_round(&sk, p) {
        return coincident_circles(s, p, cmd, a, b);
    }
    // Two straight lines made coincident lie along one line: Collinear, as in other CAD tools (#18232).
    if let Some((a, b)) = two_lines(&sk, p, cmd)? {
        if let Some(c) =
            sk.constraints.iter().find(|c| matches!(c.kind, ConstraintKind::Collinear { a: x, b: y } if (x, y) == (a, b) || (x, y) == (b, a)))
        {
            let rep = solve(&mut sk.clone());
            let made = CoincidentMade::Existing { constraint: c.id.clone(), existing: true, sketch: report_json(&rep) };
            return reply(cmd, CoincidentResult { made, param_warnings: Vec::new() });
        }
        let made = constrain(s, p, cmd, |_| Ok(ConstraintKind::Collinear { a, b }))?;
        return reply(cmd, CoincidentResult { made: CoincidentMade::Added(made), param_warnings: Vec::new() });
    }
    let pt = |k: &str| p.get(k).and_then(Value::as_str).and_then(|r| sk.resolve_point(r));
    if let Some((a, b)) = pt("a").zip(pt("b")) {
        if a == b {
            if p.get("a") == p.get("b") {
                return Err(bad(cmd, "pick two different points"));
            }
            let rep = solve(&mut sk.clone());
            let made = CoincidentMade::Merged { point: sk.points[a].id.clone(), existing: true, sketch: report_json(&rep) };
            return reply(cmd, CoincidentResult { made, param_warnings: Vec::new() });
        }
        if let Some(c) = sk.constraints.iter().find(|c| matches!(c.kind, ConstraintKind::Coincident { p, q } if (p, q) == (a, b) || (p, q) == (b, a)))
        {
            let rep = solve(&mut sk.clone());
            let made = CoincidentMade::Existing { constraint: c.id.clone(), existing: true, sketch: report_json(&rep) };
            return reply(cmd, CoincidentResult { made, param_warnings: Vec::new() });
        }
    }
    let pick = |sk: &mut Sketch| -> Result<ConstraintKind> {
        // A line's middle, `{midpoint: line}` as a selected midpoint is sent (#10311): the point
        // tied there by a Midpoint constraint stands for it, made as Horizontal/Vertical makes it.
        let middle = |sk: &mut Sketch, key: &str| -> Result<Option<usize>> {
            let Some(line) = p.get(key).and_then(|v| v.get("midpoint")) else { return Ok(None) };
            let l = curve_ref(sk, Some(line), cmd, "midpoint")?;
            AlignmentTarget::Midpoint(l).materialize(sk, cmd).map(Some)
        };
        let (a_mid, b_mid) = (middle(sk, "a")?, middle(sk, "b")?);
        let aref = p.get("a").and_then(Value::as_str).unwrap_or_default();
        let bref = p.get("b").and_then(Value::as_str);
        let b_point = match (b_mid, bref) {
            (Some(b), _) => Some(b),
            (None, Some(r)) => sk.resolve_point(r),
            (None, None) => return Err(bad(cmd, "`b` must be a point or curve")),
        };
        let bref = bref.unwrap_or_default();
        // A curve (or sketch axis) picked first and a point second: the point goes onto it.
        if a_mid.is_none()
            && sk.resolve_point(aref).is_none()
            && let Some(q) = b_point
            && let Some(c) = curve_or_axis(sk, aref)?
        {
            return Ok(ConstraintKind::PointOnCurve { p: q, c });
        }
        let a = match a_mid {
            Some(a) => a,
            None => point_ref(sk, p.get("a"), cmd, "a")?,
        };
        if let Some(b) = b_point {
            if a == b && (a_mid.is_some() || b_mid.is_some()) {
                return Err(bad(cmd, "that point is already the line's midpoint"));
            }
            return Ok(ConstraintKind::Coincident { p: a, q: b });
        }
        let c = curve_or_axis(sk, bref)?.ok_or_else(|| bad(cmd, format!("unknown entity `{bref}`")))?;
        Ok(ConstraintKind::PointOnCurve { p: a, c })
    };

    enum Outcome {
        Added(String, Option<f64>),
        Existing(String),
        Merged(String),
    }

    let mut before_edit = None;
    let mut residual = None;
    let (outcome, info) = edit(s, p, cmd, true, |sk, _| {
        let k = pick(sk)?;
        // A line's two ends on each other shrink it to a point, as a line's own end at its
        // middle does (see `c_midpoint`).
        if let ConstraintKind::Coincident { p: a, q: b } = k
            && sk.curves.iter().any(|c| matches!(c.kind, CurveKind::Line { a: x, b: y } if (x, y) == (a, b) || (x, y) == (b, a)))
        {
            return Err(bad(cmd, "a line's two ends can't be coincident: the line would shrink to a point"));
        }
        // Ordinary calls keep consistent redundant constraints, as on other fixed geometry.
        // Callers can explicitly request the stricter policy without changing that default.
        if str_(p, "if_redundant").is_some_and(|m| m.eq_ignore_ascii_case("refuse")) && only_projections(sk, &k) {
            return Err(bad(cmd, PROJECTED_ONLY));
        }
        // Midpoint already englobes PointOnCurve on the same point and line; avoid duplicates.
        if let ConstraintKind::PointOnCurve { p: q, c } = k
            && let Some(existing) = sk.constraints.iter().find(|con| {
                !con.driven
                    && match con.kind {
                        ConstraintKind::Midpoint { p: mp, l } => l == c && same_coincident_cluster(sk, mp, q),
                        ConstraintKind::PointOnCurve { p: qp, c: qc } => qc == c && same_coincident_cluster(sk, qp, q),
                        _ => false,
                    }
            })
        {
            return Ok(Outcome::Existing(existing.id.clone()));
        }
        let rep = solve(&mut sk.clone());
        before_edit = Some(rep.clone());
        let order = entity_order(sk, p);
        let used_by_curve = |sk: &Sketch, idx: usize| sk.curves.iter().any(|c| c.kind.uses(idx));
        let merge_pair = match k {
            ConstraintKind::Coincident { p: a, q: b } if used_by_curve(sk, a) && used_by_curve(sk, b) => {
                let (survive, remove) = if a < b { (a, b) } else { (b, a) };
                can_merge_points(sk, survive, remove).then_some((survive, remove))
            }
            _ => None,
        };
        let id = add_c(sk, k.clone())?;
        residual = residual_of(sk, &id);
        let holds = residual.is_some_and(|r| r <= solidcraft_sketch::CONSISTENT);
        if let Some((first, second)) = order.filter(|_| !holds) {
            apply_in_order(sk, &rep, &[first], second, cmd, std::slice::from_ref(&id))?;
        }
        if let Some((survive, remove)) = merge_pair {
            // Solve once with the temporary constraint so `survive` sits at the solved position,
            // but keep an explicit Coincident constraint when it is redundant so callers see `redundant: true`.
            let after_rep = solve(sk);
            let is_redundant = holds && rep.dof == after_rep.dof;
            if !is_redundant && let Some(surviving) = merge_points(sk, survive, remove) {
                let point_id = sk.points.get(surviving).map(|pt| pt.id.clone()).unwrap_or_default();
                return Ok(Outcome::Merged(point_id));
            }
        }
        Ok(Outcome::Added(id, residual))
    })?;

    match outcome {
        Outcome::Merged(point) => {
            reply(cmd, CoincidentResult { made: CoincidentMade::Merged { point, existing: false, sketch: info }, param_warnings: Vec::new() })
        }
        Outcome::Existing(constraint) => {
            reply(cmd, CoincidentResult { made: CoincidentMade::Existing { constraint, existing: true, sketch: info }, param_warnings: Vec::new() })
        }
        Outcome::Added(id, res) => {
            let by = redundancy(s, p, cmd, before_edit, &info, res, &id)?;
            let made = constrained(p, cmd, id, info, by)?;
            reply(cmd, CoincidentResult { made: CoincidentMade::Added(made), param_warnings: Vec::new() })
        }
    }
}

/// `a` and `b` both circles or arcs (two different ones).
fn two_round(sk: &Sketch, p: &Value) -> Option<(usize, usize)> {
    let round = |k: &str| {
        let c = sk.curve_index(p.get(k)?.as_str()?)?;
        matches!(sk.curves.get(c)?.kind, CurveKind::Circle { .. } | CurveKind::Arc { .. }).then_some(c)
    };
    let (a, b) = (round("a")?, round("b")?);
    (a != b).then_some((a, b))
}

/// Two circles or arcs made coincident lie on each other: one centre and one radius (Concentric
/// and Equal), the second pick moving onto the first, in one step. A half already there is
/// not added again.
fn coincident_circles(s: &mut Session, p: &Value, cmd: &str, a: usize, b: usize) -> Result<Value> {
    let (ids, info) = edit(s, p, cmd, true, |sk, _| {
        let rep = solve(&mut sk.clone());
        let pair = |x: usize, y: usize| (x, y) == (a, b) || (x, y) == (b, a);
        let concentric = sk.constraints.iter().any(|c| !c.driven && matches!(c.kind, ConstraintKind::Concentric { a: x, b: y } if pair(x, y)));
        let equal = sk.constraints.iter().any(|c| !c.driven && matches!(c.kind, ConstraintKind::Equal { a: x, b: y } if pair(x, y)));
        let mut ids = Vec::new();
        if !concentric {
            ids.push(add_c(sk, ConstraintKind::Concentric { a, b })?);
        }
        if !equal {
            ids.push(add_c(sk, ConstraintKind::Equal { a, b })?);
        }
        if ids.is_empty() {
            return Err(bad(cmd, "these circles already lie on each other"));
        }
        apply_in_order(sk, &rep, &[Ent::Curve(a)], Ent::Curve(b), cmd, &ids)?;
        Ok(ids)
    })?;
    let constraint = ids.first().cloned().unwrap_or_default();
    reply(cmd, CoincidentResult { made: CoincidentMade::Circles { constraint, constraints: ids, sketch: info }, param_warnings: Vec::new() })
}

/// `a` and `b` both straight lines (two different ones), by curve index.
fn two_lines(sk: &Sketch, p: &Value, cmd: &str) -> Result<Option<(usize, usize)>> {
    let curve = |key: &str| p.get(key).and_then(Value::as_str).and_then(|id| sk.curve_index(id));
    let (Some(a), Some(b)) = (curve("a"), curve("b")) else { return Ok(None) };
    if a == b {
        return Err(bad(cmd, "choose two distinct lines"));
    }
    let line = |i: usize| matches!(sk.curves.get(i).map(|curve| &curve.kind), Some(CurveKind::Line { .. }));
    if !(line(a) && line(b)) {
        return Err(bad(cmd, "two curves must both be straight lines; otherwise choose a point and a curve"));
    }
    Ok(Some((a, b)))
}

fn two_curves(sk: &Sketch, p: &Value, cmd: &str) -> Result<(usize, usize)> {
    Ok((curve_ref(sk, p.get("a"), cmd, "a")?, curve_ref(sk, p.get("b"), cmd, "b")?))
}

/// The two picks of a two-curve constraint, refused when they are one curve: parallel,
/// collinear, equal or concentric with itself always holds (it was added as a constraint that
/// does nothing), and perpendicular or tangent to itself can't, which the solve reported as
/// geometry that can't move. Coincident already refuses a point with itself.
fn two_different<T: PartialEq>(cmd: &str, (a, b): (T, T)) -> Result<(T, T)> {
    if a == b {
        return Err(bad(cmd, "`a` and `b` are the same curve: pick two different ones"));
    }
    Ok((a, b))
}

/// Two curves where either may be a sketch axis (`x` / `y`, see [`line_or_axis_ref`]).
fn two_curves_or_axes(sk: &mut Sketch, p: &Value, cmd: &str) -> Result<(usize, usize)> {
    Ok((line_or_axis_ref(sk, p.get("a"), cmd, "a")?, line_or_axis_ref(sk, p.get("b"), cmd, "b")?))
}

/// Tangent's refusal of two straight lines (#39496); the window shows it in its own language.
pub const TANGENT_TWO_LINES: &str = "Tangent needs at least one circle, arc or other curve. For a circle that touches both lines use 2-Tangent Circle, for a rounded corner use Fillet.";

fn c_tangent(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.constraint.tangent";
    if let Some(made) = super::sketch_3d::relation_3d(s, p, cmd)? {
        return reply(cmd, TangentResult { made: TangentMade::Curves(made), param_warnings: Vec::new() });
    }
    let p = &super::sketch_project::project_operands(s, p, cmd, &["a", "b"])?;
    let sk = sketch_store::read_for_command(s, p, cmd)?;
    if tangent_end(&sk, p, "a").is_some() || tangent_end(&sk, p, "b").is_some() {
        return tangent_at_end(s, p, cmd);
    }
    let made = constrain(s, p, cmd, |sk| {
        let (a, b) = two_different(cmd, two_curves_or_axes(sk, p, cmd)?)?;
        let is_line = |i: usize| matches!(sk.curves.get(i).map(|c| &c.kind), Some(CurveKind::Line { .. }));
        if is_line(a) && is_line(b) {
            return Err(bad(cmd, TANGENT_TWO_LINES));
        }
        Ok(ConstraintKind::Tangent { a, b })
    })?;
    reply(cmd, TangentResult { made: TangentMade::Curves(made), param_warnings: Vec::new() })
}

/// The point a Tangent operand names when it names no curve and no sketch axis (#12092). `x` and
/// `y` name the axes even before their lines exist, as in [`line_or_axis_ref`].
fn tangent_end(sk: &Sketch, p: &Value, key: &str) -> Option<usize> {
    let id = p.get(key)?.as_str()?;
    if sk.curve_index(id).is_some() || solidcraft_sketch::sketch_axis_geom(id).is_some() {
        return None;
    }
    sk.resolve_point(id)
}

/// The one curve that ends at point `q`, leaving out `other`; `None` when no curve or more than
/// one does.
fn ended_by(sk: &Sketch, q: usize, other: Option<usize>) -> Option<usize> {
    let mut owners = sk
        .curves
        .iter()
        .enumerate()
        .filter(|(i, c)| Some(*i) != other && c.kind.ends().is_some_and(|(start, end)| start == q || end == q))
        .map(|(i, _)| i);
    let first = owners.next()?;
    owners.next().is_none().then_some(first)
}

/// Whether `k` already holds through the sketch's own constraints, so Tangent need not add it
/// (#12092): the same constraint (a coincident in either order), or a point on a curve that is one
/// of that curve's ends or is joined to one by a coincident.
fn already_held(sk: &Sketch, k: &ConstraintKind) -> bool {
    let joined = |p: usize, q: usize| {
        p == q
            || sk
                .constraints
                .iter()
                .any(|c| !c.driven && matches!(c.kind, ConstraintKind::Coincident { p: x, q: y } if (x, y) == (p, q) || (x, y) == (q, p)))
    };
    match *k {
        ConstraintKind::Coincident { p, q } => joined(p, q),
        ConstraintKind::PointOnCurve { p, c } => {
            sk.curves.get(c).and_then(|curve| curve.kind.ends()).is_some_and(|(start, end)| joined(p, start) || joined(p, end))
                || sk.constraints.iter().any(|x| !x.driven && x.kind == *k)
        }
        _ => sk.constraints.iter().any(|c| !c.driven && c.kind == *k),
    }
}

/// Tangent with a curve's end point for `a` or `b` (#12092): that end lies on the other curve,
/// or on the other end point, and the curve it ends is tangent to the other curve there. Both
/// constraints come in one step. A line's end picked with a curve is what moves; otherwise the
/// first pick stays and the second moves, as with two curves.
fn tangent_at_end(s: &mut Session, p: &Value, cmd: &str) -> Result<Value> {
    let not_an_end = |key: &str| {
        let id = p.get(key).and_then(Value::as_str).unwrap_or_default();
        bad(cmd, format!("`{id}` is not the end of one curve: pick a curve, or the end point of a line or an arc"))
    };
    let mut before = None;
    let mut residual = None;
    let (out, info) = edit(s, p, cmd, true, |sk, _| {
        let rep = solve(&mut sk.clone());
        before = Some(rep.clone());
        let (pa, pb) = (tangent_end(sk, p, "a"), tangent_end(sk, p, "b"));
        let ca = if pa.is_none() { Some(line_or_axis_ref(sk, p.get("a"), cmd, "a")?) } else { None };
        let cb = if pb.is_none() { Some(line_or_axis_ref(sk, p.get("b"), cmd, "b")?) } else { None };
        let end_owner = |key: &str| {
            p.get(key)
                .and_then(Value::as_str)
                .and_then(|r| r.strip_suffix(".start").or_else(|| r.strip_suffix(".end")))
                .and_then(|c| sk.curve_index(c))
        };
        let a = match (ca, pa) {
            (Some(c), _) => c,
            (None, Some(q)) => end_owner("a").or_else(|| ended_by(sk, q, cb)).ok_or_else(|| not_an_end("a"))?,
            (None, None) => return Err(not_an_end("a")),
        };
        let b = match (cb, pb) {
            (Some(c), _) => c,
            (None, Some(q)) => end_owner("b").or_else(|| ended_by(sk, q, Some(a))).ok_or_else(|| not_an_end("b"))?,
            (None, None) => return Err(not_an_end("b")),
        };
        let (a, b) = two_different(cmd, (a, b))?;
        let touch = match (pa, pb) {
            (Some(q), Some(r)) if q != r => Some(ConstraintKind::Coincident { p: q, q: r }),
            (Some(q), None) => Some(ConstraintKind::PointOnCurve { p: q, c: b }),
            (None, Some(r)) => Some(ConstraintKind::PointOnCurve { p: r, c: a }),
            _ => None,
        };
        // A joint: the end already lies on the other curve (it is that curve's end, or joined to it).
        let joint = touch.is_none() || touch.as_ref().is_some_and(|k| already_held(sk, k));
        let mut ids = Vec::new();
        if let Some(k) = touch.filter(|_| !joint) {
            ids.push(add_c(sk, k)?);
        }
        let tangent = add_c(sk, ConstraintKind::Tangent { a, b })?;
        ids.push(tangent.clone());
        // As in `constrain`: what already holds needs nothing moved, and is then redundant when it
        // removes no degree of freedom (see `redundancy`).
        residual = ids.iter().try_fold(0.0_f64, |worst, id| residual_of(sk, id).map(|r| worst.max(r)));
        if residual.is_some_and(|r| r <= solidcraft_sketch::CONSISTENT) {
            return Ok((tangent, ids));
        }
        // A line's end and a curve, in either order: only that end moves, so the line turns about
        // its other end and gets longer or shorter to meet the curve (#12092). At a joint that end
        // can't leave the other curve: the curve it ends stays, and the other curve moves. Otherwise,
        // as for two curves, the first pick stays and the second moves.
        let end = match (pa, pb) {
            (Some(q), None) => Some((q, a, b)),
            (None, Some(r)) => Some((r, b, a)),
            _ => None,
        };
        let far = end.filter(|_| !joint).and_then(|(q, line, other)| match sk.curves.get(line).map(|c| &c.kind) {
            Some(k @ CurveKind::Line { .. }) => k.ends().map(|(start, end)| (q, if start == q { end } else { start }, other)),
            _ => None,
        });
        let (stay, moves) = end.filter(|_| joint).map_or((a, b), |(_, own, other)| (own, other));
        match far {
            Some((q, f, other)) => apply_in_order(sk, &rep, &[Ent::Curve(other), Ent::Point(f)], Ent::Point(q), cmd, &ids)?,
            None => apply_in_order(sk, &rep, &[Ent::Curve(stay)], Ent::Curve(moves), cmd, &ids)?,
        }
        Ok((tangent, ids))
    })?;
    let (constraint, constraints) = out;
    let by = redundancy(s, p, cmd, before, &info, residual, &constraint)?;
    if let Some(by) = &by {
        keep_redundant(p, cmd, by)?;
    }
    let made = TangentMade::End { constraint, constraints, sketch: info, redundant: by.as_ref().map(|_| true), determined_by: by };
    reply(cmd, TangentResult { made, param_warnings: Vec::new() })
}
fn c_equal(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(made) = super::sketch_3d::relation_3d(s, p, "sketch.constraint.equal")? {
        return reply("sketch.constraint.equal", EqualResult { made: EqualMade::Pair(made), param_warnings: Vec::new() });
    }
    if let Some(list) = p.get("curves") {
        let cmd = "sketch.constraint.equal";
        let sk = sketch_store::read(&s.doc, sketch_store::target(s, p, cmd)?)?;
        if list.as_array().into_iter().flatten().filter_map(Value::as_str).any(|id| sk.wire_index(id).is_some()) {
            return Err(bad(cmd, "3D curves take Equal a pair at a time: give `a` and `b`"));
        }
        return equal_curves(s, p);
    }
    let p = &super::sketch_project::project_operands(s, p, "sketch.constraint.equal", &["a", "b"])?;
    let cmd = "sketch.constraint.equal";
    let made = constrain(s, p, cmd, |sk| {
        let (a, b) = two_different(cmd, two_curves(sk, p, cmd)?)?;
        equal_kind(sk, a, b, cmd)
    })?;
    reply(cmd, EqualResult { made: EqualMade::Pair(made), param_warnings: Vec::new() })
}

/// A line and an arc compare lengths (#37699). Store the line first regardless of pick order.
fn equal_line_arc(sk: &Sketch, a: usize, b: usize) -> Option<ConstraintKind> {
    match (&sk.curves.get(a)?.kind, &sk.curves.get(b)?.kind) {
        (CurveKind::Line { .. }, CurveKind::Arc { .. }) => Some(ConstraintKind::EqualLineArc { a, b }),
        (CurveKind::Arc { .. }, CurveKind::Line { .. }) => Some(ConstraintKind::EqualLineArc { a: b, b: a }),
        _ => None,
    }
}

/// Ordinary Equal compares lengths, radii or both half-axes (#24228). It reads any other
/// curve's radius as 0. Designs that saved such a pair keep it as it was.
fn equal_kind(sk: &Sketch, a: usize, b: usize, cmd: &str) -> Result<ConstraintKind> {
    if let Some(kind) = equal_line_arc(sk, a, b) {
        return Ok(kind);
    }
    #[derive(PartialEq)]
    enum Size {
        Length,
        Radius,
        HalfAxes,
    }
    let size = |c: usize| match sk.curves.get(c).map(|c| &c.kind) {
        Some(CurveKind::Line { .. }) => Some(Size::Length),
        Some(CurveKind::Circle { .. } | CurveKind::Arc { .. }) => Some(Size::Radius),
        Some(CurveKind::Ellipse { .. }) => Some(Size::HalfAxes),
        // A curvature-continuous round has a radius as an arc does.
        Some(kind) if kind.lead_in().is_some() => Some(Size::Radius),
        _ => None,
    };
    match (size(a), size(b)) {
        (Some(x), Some(y)) if x == y => Ok(ConstraintKind::Equal { a, b }),
        _ => {
            let name = |c: usize| sk.curves.get(c).map(|c| c.id.clone()).unwrap_or_default();
            Err(bad(
                cmd,
                format!(
                    "`{}` and `{}` can't be made equal: Equal takes two lines, two circles or arcs, or two ellipses. A line can also match the length along a circular arc.",
                    name(a),
                    name(b)
                ),
            ))
        }
    }
}

/// Equal over a list of curves (#4985): each one is made equal to the first, in one edit (one
/// undo step). A pair already made equal is not constrained twice. The solve moves as little as it
/// can, so a dimensioned curve keeps its size and the others take it, whatever the order.
fn equal_curves(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.constraint.equal";
    if let Some(Value::Array(items)) = p.get("curves") {
        if items.len() > crate::params::MAX_STRING_LIST {
            return Err(bad(cmd, format!("`curves` may list at most {}", crate::params::MAX_STRING_LIST)));
        }
        for (i, item) in items.iter().enumerate() {
            if !item.is_string() && !super::sketch_project::model_ref(item) {
                return Err(bad(cmd, format!("`curves` must list names; the entry {} is {item}", i + 1)));
            }
        }
        if !(2..=200).contains(&items.len()) {
            return Err(bad(cmd, "`curves` must list 2 to 200 lines, circles/arcs or ellipses"));
        }
    }
    let p = &super::sketch_project::project_operand_array(s, p, cmd, "curves", false)?;
    let ids = string_list(cmd, p, "curves")?;
    if !(2..=200).contains(&ids.len()) {
        return Err(bad(cmd, "`curves` must list 2 to 200 lines, circles/arcs or ellipses"));
    }
    let (out, info) = edit(s, p, cmd, true, |sk, _| {
        let mut curves: Vec<usize> = Vec::with_capacity(ids.len());
        for id in &ids {
            let c = sk.curve_index(id).ok_or_else(|| bad(cmd, format!("unknown curve `{id}`")))?;
            if curves.contains(&c) {
                return Err(bad(cmd, format!("`{id}` is listed twice")));
            }
            curves.push(c);
        }
        let Some((&first, rest)) = curves.split_first() else { return Err(bad(cmd, "`curves` is empty")) };
        let mut out = Vec::new();
        for &c in rest {
            let kind = equal_kind(sk, first, c, cmd)?;
            if rest.len() > 1 && matches!(kind, ConstraintKind::EqualLineArc { .. }) {
                return Err(bad(cmd, "Equal takes a line and a circular arc only as a pair"));
            }
            if sk.same_constraint(&kind).is_none() {
                out.push(add_c(sk, kind)?);
            }
        }
        Ok(out)
    })?;
    reply(cmd, EqualResult { made: EqualMade::Curves { constraints: out, sketch: info }, param_warnings: Vec::new() })
}
fn c_parallel(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(made) = super::sketch_3d::relation_3d(s, p, "sketch.constraint.parallel")? {
        return reply("sketch.constraint.parallel", ConstraintResult { made, param_warnings: Vec::new() });
    }
    let p = &super::sketch_project::project_operands(s, p, "sketch.constraint.parallel", &["a", "b"])?;
    constrain_reply(s, p, "sketch.constraint.parallel", |sk| {
        two_curves_or_axes(sk, p, "sketch.constraint.parallel")
            .and_then(|ab| two_different("sketch.constraint.parallel", ab))
            .map(|(a, b)| ConstraintKind::Parallel { a, b })
    })
}
fn c_perpendicular(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(made) = super::sketch_3d::relation_3d(s, p, "sketch.constraint.perpendicular")? {
        return reply("sketch.constraint.perpendicular", ConstraintResult { made, param_warnings: Vec::new() });
    }
    let p = &super::sketch_project::project_operands(s, p, "sketch.constraint.perpendicular", &["a", "b"])?;
    constrain_reply(s, p, "sketch.constraint.perpendicular", |sk| {
        two_curves_or_axes(sk, p, "sketch.constraint.perpendicular")
            .and_then(|ab| two_different("sketch.constraint.perpendicular", ab))
            .map(|(a, b)| ConstraintKind::Perpendicular { a, b })
    })
}
fn c_concentric(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.constraint.concentric";
    let p = &super::sketch_project::project_operands(s, p, cmd, &["a", "b"])?;
    constrain_reply(s, p, cmd, |sk| {
        let centre = |key: &str| {
            let curve = sk.curves.get(sk.curve_index(p.get(key)?.as_str()?)?)?;
            match curve.kind {
                CurveKind::Circle { c, .. } | CurveKind::Arc { c, .. } => Some(c),
                _ => None,
            }
        };
        let point = |key: &str| sk.resolve_point(p.get(key)?.as_str()?);
        if let Some((p, q)) = centre("a").zip(point("b")).or_else(|| centre("b").zip(point("a"))) {
            return Ok(ConstraintKind::Coincident { p, q });
        }
        two_curves(sk, p, cmd).and_then(|ab| two_different(cmd, ab)).map(|(a, b)| ConstraintKind::Concentric { a, b })
    })
}
fn c_collinear(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(made) = super::sketch_3d::relation_3d(s, p, "sketch.constraint.collinear")? {
        return reply("sketch.constraint.collinear", ConstraintResult { made, param_warnings: Vec::new() });
    }
    let p = &super::sketch_project::project_operands(s, p, "sketch.constraint.collinear", &["a", "b"])?;
    constrain_reply(s, p, "sketch.constraint.collinear", |sk| {
        two_curves_or_axes(sk, p, "sketch.constraint.collinear")
            .and_then(|ab| two_different("sketch.constraint.collinear", ab))
            .map(|(a, b)| ConstraintKind::Collinear { a, b })
    })
}
fn c_midpoint(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.constraint.midpoint";
    let p = &*super::sketch_3d::selected_points(s, p, cmd, &["a", "b", "point", "line"]);
    if let Some(reply) = super::sketch_3d::midpoint_3d(s, p, cmd)? {
        return Ok(reply);
    }
    midpoint_ids_known(s, p, cmd)?;
    let p = &super::sketch_project::project_operands(s, p, cmd, &["a", "b", "point", "line"])?;
    let p = &line_stays(s, p, cmd);
    let pick = |sk: &mut Sketch| -> Result<ConstraintKind> {
        if p.get("a").is_none() && p.get("b").is_none() {
            return Ok(ConstraintKind::Midpoint { p: point_ref(sk, p.get("point"), cmd, "point")?, l: curve_ref(sk, p.get("line"), cmd, "line")? });
        }
        // `a` and `b` in pick order: a point and a line either way round, or two lines.
        let entity = |k: &str| -> Result<Ent> {
            let r = p.get(k).and_then(Value::as_str).ok_or_else(|| bad(cmd, format!("`{k}` must be a point or line id")))?;
            match sk.resolve_point(r) {
                Some(i) => Ok(Ent::Point(i)),
                None => sk.curve_index(r).map(Ent::Curve).ok_or_else(|| bad(cmd, format!("unknown sketch point or curve `{r}`"))),
            }
        };
        let is_line = |sk: &Sketch, c: usize| matches!(sk.curves.get(c).map(|c| &c.kind), Some(CurveKind::Line { .. }));
        let is_arc = |sk: &Sketch, c: usize| matches!(sk.curves.get(c).map(|c| &c.kind), Some(CurveKind::Arc { .. }));
        match (entity("a")?, entity("b")?) {
            (Ent::Point(q), Ent::Curve(l)) | (Ent::Curve(l), Ent::Point(q)) if is_line(sk, l) || is_arc(sk, l) => {
                Ok(ConstraintKind::Midpoint { p: q, l })
            }
            // Two lines: their midpoints meet. One point sits at the middle of both, reusing
            // a midpoint either line already has, so nothing new is saved in the design.
            (Ent::Curve(a), Ent::Curve(b)) if is_line(sk, a) && is_line(sk, b) => {
                if a == b {
                    return Err(bad(cmd, "pick two different lines"));
                }
                let (q, l) = match (existing_midpoint(sk, a), existing_midpoint(sk, b)) {
                    (Some(q), _) => (q, b),
                    (None, Some(q)) => (q, a),
                    (None, None) => (AlignmentTarget::Midpoint(a).materialize(sk, cmd)?, b),
                };
                if existing_midpoint_of(sk, q, l) {
                    return Err(bad(cmd, "these lines already share their midpoint"));
                }
                Ok(ConstraintKind::Midpoint { p: q, l })
            }
            _ => Err(bad(cmd, "MidPoint needs a point and a line or an arc, or two lines")),
        }
    };
    constrain_reply(s, p, cmd, |sk| {
        let k = pick(sk)?;
        // A line's own end at its middle shrinks the line to a point; an angle, tangent or
        // parallel on it afterwards had no direction to hold and threw points millions of
        // millimetres away.
        if let ConstraintKind::Midpoint { p: q, l } = k {
            if matches!(sk.curves.get(l).map(|c| &c.kind), Some(CurveKind::Line { a, b }) if *a == q || *b == q) {
                return Err(bad(cmd, "a line's own end can't be its midpoint: the line would shrink to a point"));
            }
            // Midpoint subsumes PointOnCurve on the same point (or coincident cluster) and line.
            let redundant_pocs: Vec<String> = sk
                .constraints
                .iter()
                .filter(|c| matches!(c.kind, ConstraintKind::PointOnCurve { p: cp, c: cl } if cl == l && same_coincident_cluster(sk, cp, q)))
                .map(|c| c.id.clone())
                .collect();
            if !redundant_pocs.is_empty() {
                sk.constraints.retain(|c| !redundant_pocs.contains(&c.id));
            }
        }
        if let ConstraintKind::Midpoint { p: q, l } = k
            && matches!(sk.curves.get(l).map(|c| &c.kind), Some(CurveKind::Arc { a, b, .. }) if *a == q || *b == q)
        {
            return Err(bad(cmd, "an arc's own end can't be its midpoint: the arc would shrink to a point"));
        }
        Ok(k)
    })
}

/// Refuses a MidPoint id that names nothing in the sketch, with the reference that names another
/// sketch's curve or point (#29512). Ids repeat from one sketch to the next, so the command never
/// picks the sketch itself; the refusal names one only when no other sketch has the id.
fn midpoint_ids_known(s: &Session, p: &Value, cmd: &str) -> Result<()> {
    // A sheet sketch takes no geometry of other sketches.
    if s.sheet_sketching() {
        return Ok(());
    }
    let target = sketch_store::target(s, p, cmd)?;
    let sk = sketch_store::read(&s.doc, target)?;
    // Each key, and whether it takes a curve and a point.
    let keys = if p.get("a").is_none() && p.get("b").is_none() {
        [("point", false, true), ("line", true, false)]
    } else {
        [("a", true, true), ("b", true, true)]
    };
    for (key, curve, point) in keys {
        let Some(id) = p.get(key).and_then(Value::as_str) else { continue };
        if sk.resolve_point(id).is_some() || sk.curve_index(id).is_some() || super::sketch_3d::is_3d(sk, id) {
            continue;
        }
        let mut owners = s.doc.features.iter().filter(|f| f.id != target).filter_map(|f| match &f.kind {
            FeatureKind::Sketch { sketch, .. } if curve && sketch.curve_index(id).is_some() => Some((f, "curve")),
            FeatureKind::Sketch { sketch, .. } if point && sketch.resolve_point(id).is_some() => Some((f, "point")),
            _ => None,
        });
        let how = match (owners.next(), owners.next()) {
            (Some((f, kind)), None) => format!("sketch `{}` has it, so give it as {{\"sketch\": {}, \"{kind}\": \"{id}\"}}", f.name, f.id),
            _ => {
                let kind = if curve { "curve" } else { "point" };
                format!("give a {kind} of another sketch as {{\"sketch\": <its id or name>, \"{kind}\": \"<{kind} id>\"}}")
            }
        };
        let here = if p.get("sketch").is_some_and(|v| !v.is_null()) { "the sketch that `sketch` names" } else { "the sketch being edited" };
        return Err(bad(cmd, format!("unknown sketch point or curve `{id}`: it is not in {here}; {how}")));
    }
    Ok(())
}

/// A point and a line picked for MidPoint, the point first: the line first instead, so the point
/// goes to the line's middle and the line stays (the first pick stays, see `apply_in_order`).
/// Picked the other way, the line turned about its far end to bring its middle to the point (an
/// end of another line clicked, then the line it should sit in the middle of). The line still
/// moves when the point can't.
fn line_stays(s: &Session, p: &Value, cmd: &str) -> Value {
    // `point` and `line` naming an arc (the context menu's form): the arc stays and the point goes
    // to its middle, as if the arc had been picked first. Without an order the solver moved
    // whichever was cheaper, and brought the arc to the point.
    let arc_first = (|| {
        if p.get("a").is_some() || p.get("b").is_some() {
            return None;
        }
        let (point, line) = (p.get("point")?, p.get("line")?);
        let sk = sketch_store::read(&s.doc, sketch_store::target(s, p, cmd).ok()?).ok()?;
        sk.curve_index(line.as_str()?).filter(|c| matches!(sk.curves.get(*c).map(|c| &c.kind), Some(CurveKind::Arc { .. })))?;
        let mut q = p.clone();
        let object = q.as_object_mut()?;
        object.remove("point");
        object.remove("line");
        object.insert("a".into(), line.clone());
        object.insert("b".into(), point.clone());
        Some(q)
    })();
    if let Some(q) = arc_first {
        return q;
    }
    let swapped = (|| {
        let sk = sketch_store::read_for_command(s, p, cmd).ok()?;
        let (a, b) = (p.get("a")?.as_str()?, p.get("b")?.as_str()?);
        let line = sk.curve_index(b).filter(|c| matches!(sk.curves.get(*c).map(|c| &c.kind), Some(CurveKind::Line { .. } | CurveKind::Arc { .. })));
        (sk.curve_index(a).is_none() && sk.resolve_point(a).is_some() && line.is_some()).then(|| {
            let mut q = p.clone();
            q["a"] = json!(b);
            q["b"] = json!(a);
            q
        })
    })();
    swapped.unwrap_or_else(|| p.clone())
}

/// Point `q` is already tied to the middle of line `l`.
fn existing_midpoint_of(sk: &Sketch, q: usize, l: usize) -> bool {
    sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Midpoint { p, l: line } if p == q && line == l) && !c.driven)
}

/// The centre of a symmetry about a point (#1075): `point`, or `line` naming a point rather than
/// a curve or a sketch axis (the origin picked as the third entity).
fn symmetry_center(sk: &Sketch, p: &Value, cmd: &str) -> Result<Option<usize>> {
    if let Some(r) = p.get("point") {
        return point_ref(sk, Some(r), cmd, "point").map(Some);
    }
    let Some(id) = p.get("line").and_then(Value::as_str) else { return Ok(None) };
    if sk.curve_index(id).is_some() || matches!(id, "x" | "y") {
        return Ok(None);
    }
    Ok(sk.resolve_point(id))
}

/// Points `a` and `b` symmetric about point `c`: a construction line from `a` to `b` with `c`
/// at its midpoint.
fn symmetric_about_point(sk: &mut Sketch, a: usize, b: usize, c: usize, cmd: &str) -> Result<String> {
    if a == b || a == c || b == c {
        return Err(bad(cmd, "symmetry about a point needs two other points"));
    }
    let l = sk.add_line_pts(a, b, None)?;
    if let Some(cu) = sk.curves.get_mut(l) {
        cu.construction = true;
    }
    add_c(sk, ConstraintKind::Midpoint { p: c, l })
}

/// Is point `q` an end of arc `c`: one of its end points, or a point where one of them is?
fn arc_end(sk: &Sketch, c: usize, q: usize) -> bool {
    let Some(CurveKind::Arc { a, b, .. }) = sk.curves.get(c).map(|x| &x.kind) else { return false };
    let at = |i: usize| sk.point(i);
    *a == q || *b == q || at(q).is_some_and(|pq| [*a, *b].iter().any(|e| at(*e).is_some_and(|pe| pe.dist(pq) < 1e-9)))
}

fn c_symmetry(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.constraint.symmetry";
    let mode = SymmetryMode::read(p.get("mode")).map_err(|err| bad(cmd, err))?;
    let mode_left_out = p.get("mode").is_none();
    if let Some(reply) = super::sketch_3d::symmetry_3d(s, p, cmd)? {
        return Ok(reply);
    }
    let about_origin_axis = p.get("line").is_some_and(|line| line.get("axis").is_some());
    let p = &super::sketch_project::project_operands(s, p, cmd, &["a", "b", "line", "point"])?;
    let mut mirrored_lines_instead = false;
    let (ids, info) = edit(s, p, cmd, true, |sk, _| {
        // The line an origin axis comes in as is reference geometry: it stays out of profiles, as
        // the lines for the sketch's own axes and for Mirror's axis do (#45719).
        if about_origin_axis
            && let Some(line) = p.get("line").and_then(Value::as_str).and_then(|id| sk.curve_index(id))
            && let Some(curve) = sk.curves.get_mut(line)
        {
            curve.construction = true;
        }
        let center = symmetry_center(sk, p, cmd)?;
        if matches!(mode, SymmetryMode::Lines) {
            if center.is_some() {
                return Err(bad(cmd, "lines mode needs a symmetry line or sketch axis"));
            }
            let a = curve_ref(sk, p.get("a"), cmd, "a")?;
            let b = curve_ref(sk, p.get("b"), cmd, "b")?;
            let l = line_or_axis_ref(sk, p.get("line"), cmd, "line")?;
            return symmetry_lines(sk, a, b, l, cmd);
        }
        if let Some(c) = center {
            return symmetry_about_point(sk, p, c, cmd);
        }
        let l = line_or_axis_ref(sk, p.get("line"), cmd, "line")?;
        let ra = p.get("a").and_then(Value::as_str).ok_or_else(|| bad(cmd, "`a` must be a point or curve"))?;
        let rb = p.get("b").and_then(Value::as_str).ok_or_else(|| bad(cmd, "`b` must be a point or curve"))?;
        let before = sk.clone();
        let rep = solve(&mut before.clone());
        let order = ent(sk, ra).zip(ent(sk, rb));
        let mut out = Vec::new();
        let mut lines = None;
        match (sk.resolve_point(ra), sk.resolve_point(rb)) {
            (Some(a), Some(b)) => out.push(add_c(sk, ConstraintKind::Symmetric { p: a, q: b, l })?),
            _ => {
                // Two curves: circles/arcs mirror their centres and keep equal radii; lines mirror
                // their end points.
                let ca = sk.curve_index(ra).ok_or_else(|| bad(cmd, format!("unknown entity `{ra}`")))?;
                let cb = sk.curve_index(rb).ok_or_else(|| bad(cmd, format!("unknown entity `{rb}`")))?;
                match (sk.curves.get(ca).map(|c| c.kind.clone()), sk.curves.get(cb).map(|c| c.kind.clone())) {
                    (Some(CurveKind::Line { a: a0, b: a1 }), Some(CurveKind::Line { a: b0, b: b1 })) => {
                        // Opposite sides of a rectangle run in opposite directions: pair each end
                        // with the end of the other line nearest its mirror image (#2961, #2940).
                        let (p0, p1) = if mirror_pairing_is_crossed(sk, l, [a0, a1], [b0, b1]) { (b1, b0) } else { (b0, b1) };
                        out.push(add_c(sk, ConstraintKind::Symmetric { p: a0, q: p0, l })?);
                        out.push(add_c(sk, ConstraintKind::Symmetric { p: a1, q: p1, l })?);
                        lines = mode_left_out.then_some((ca, cb));
                    }
                    (Some(_), Some(_)) => {
                        let pa = round_center(sk, ca).ok_or_else(|| bad(cmd, "symmetry needs two lines or two circles/arcs"))?;
                        let pb = round_center(sk, cb).ok_or_else(|| bad(cmd, "symmetry needs two lines or two circles/arcs"))?;
                        out.push(add_c(sk, ConstraintKind::Symmetric { p: pa, q: pb, l })?);
                        out.push(add_c(sk, ConstraintKind::Equal { a: ca, b: cb })?);
                    }
                    _ => return Err(bad(cmd, "symmetry needs two points or two curves")),
                }
            }
        }
        // The first entity and the symmetry line stay; the second mirrors onto it.
        if let Some((a, b)) = order
            && let Err(refused) = apply_in_order(sk, &rep, &[a, Ent::Curve(l)], b, cmd, &out)
        {
            // Two lines whose ends cannot mirror (they keep different lengths, say) may still
            // mirror as lines, when the call left the mode open (#30210). The refusal stays the
            // one about the ends, the mode the call was read in.
            let Some((ca, cb)) = lines else { return Err(refused) };
            *sk = before;
            mirrored_lines_instead = true;
            return symmetry_lines(sk, ca, cb, l, cmd).map_err(|_| refused);
        }
        Ok(out)
    })?;
    let note = mirrored_lines_instead.then(|| solidcraft_ui_text::format_with_shared_english("sketch.symmetry_lines_mirrored", &[]));
    reply(cmd, SymmetryResult { constraints: ids, sketch: info, note, param_warnings: Vec::new() })
}

/// Mirror the supporting lines. Keep the first line and the axis where possible.
fn symmetry_lines(sk: &mut Sketch, a: usize, b: usize, l: usize, cmd: &str) -> Result<Vec<String>> {
    let mut before = sk.clone();
    let id = add_c(sk, ConstraintKind::SymmetricLines { a, b, l })?;
    // Already mirrored lines can both be fixed, leaving no geometry for the ordered solve to move.
    // The residual is an absolute distance: for a short segment it is judged against the
    // segment's own length, so a sub-micron line is not taken for mirrored while it is turned.
    let scale = [a, b].iter().filter_map(|&i| line_pts(sk, i)).map(|(p, q)| p.dist(q)).fold(f64::INFINITY, f64::min);
    let tolerance = solidcraft_sketch::CONSISTENT.min(1e-9 * scale);
    if residual_of(sk, &id).is_some_and(|r| r > tolerance) {
        let rep = solve(&mut before);
        let b_locked = ent_locked(sk, &rep, Ent::Curve(b));
        let seed = if b_locked && ent_locked(sk, &rep, Ent::Curve(a)) {
            seed_symmetry_axis(sk, &rep, a, b, l)
        } else {
            let (source, mover) = if b_locked { (b, a) } else { (a, b) };
            seed_perpendicular_symmetry(sk, &rep, source, mover, l)
        };
        if let Some(trial) = seed {
            *sk = trial;
        } else {
            let first = [Ent::Curve(a), Ent::Curve(l)];
            apply_in_order_with_size(sk, &rep, &first, Ent::Curve(b), cmd, std::slice::from_ref(&id), false)?;
        }
    }
    Ok(vec![id])
}

/// Seed the moving line onto the mirror of the source's support, turned to its direction and
/// keeping its own length, at any angle and any scale (the solve alone would project it and
/// keep only `len * cos(angle)`). The held solve still has to satisfy the sketch's other constraints.
fn seed_perpendicular_symmetry(sk: &Sketch, rep: &SolveReport, a: usize, b: usize, l: usize) -> Option<Sketch> {
    let (a0, a1) = line_pts(sk, a)?;
    let (o, e) = line_pts(sk, l)?;
    let target = mirror_target(a0, a1, o, e)?;
    let hold = hold_of(sk, &[Ent::Curve(a), Ent::Curve(l)], false);
    seed_line_on(sk, rep, b, &hold, target.anchor, target.direction)
}

/// When both line supports are fixed, the movable axis lies on a bisector. Seeding it avoids
/// a stationary solve when the reflection starts at right angles to its target.
fn seed_symmetry_axis(sk: &Sketch, rep: &SolveReport, a: usize, b: usize, l: usize) -> Option<Sketch> {
    let (a0, a1) = line_pts(sk, a)?;
    let (b0, b1) = line_pts(sk, b)?;
    let (l0, l1) = line_pts(sk, l)?;
    let (anchor, directions) = axis_supports(a0, a1, b0, b1, (l0 + l1) * 0.5)?;
    let hold = hold_of(sk, &[Ent::Curve(a), Ent::Curve(b)], false);
    directions
        .into_iter()
        .flatten()
        .filter_map(|d| {
            let trial = seed_line_on(sk, rep, l, &hold, anchor, d)?;
            let (p, q) = line_pts(&trial, l)?;
            Some((seed_distance(p, q, l0, l1), trial))
        })
        .min_by(|(left, _), (right, _)| left.total_cmp(right))
        .map(|(_, trial)| trial)
}

/// Place the free ends of a line along a candidate support while keeping its size when both
/// ends can move. The solve verifies all the sketch's constraints with the other lines held.
fn seed_line_on(sk: &Sketch, rep: &SolveReport, line: usize, hold: &Hold, anchor: Vec2, direction: Vec2) -> Option<Sketch> {
    let mut trial = line_put_on(sk, rep, line, hold, anchor, direction)?;
    (solve_with(&mut trial, hold, None, Analysis::StatusOnly, None).ok() && shrunk(sk, &trial).is_none() && !flung(sk, &trial)).then_some(trial)
}

/// The sketch with the ends of `line` that can move, and that `hold` doesn't hold, put on a support.
fn line_put_on(sk: &Sketch, rep: &SolveReport, line: usize, hold: &Hold, anchor: Vec2, direction: Vec2) -> Option<Sketch> {
    let (p0, p1) = line_pts(sk, line)?;
    let CurveKind::Line { a: p, b: q } = sk.curves.get(line)?.kind else { return None };
    let movable = |i| !hold.points.contains(&i) && !ent_locked(sk, rep, Ent::Point(i));
    let (new_p, new_q) = line_on_support(p0, p1, (movable(p), movable(q)), anchor, direction)?;
    let mut trial = sk.clone();
    if let Some(pos) = new_p {
        trial.points.get_mut(p)?.pos = pos;
    }
    if let Some(pos) = new_q {
        trial.points.get_mut(q)?.pos = pos;
    }
    Some(trial)
}

/// True when the ends of line `a` mirror (about the line `l`) closer onto the ends of `b` crossed
/// (`a0` with `b1`, `a1` with `b0`) than in order. A degenerate symmetry line keeps the order.
fn mirror_pairing_is_crossed(sk: &Sketch, l: usize, a: [usize; 2], b: [usize; 2]) -> bool {
    let Some((o, e)) = line_pts(sk, l) else { return false };
    let d = e - o;
    let len2 = d.x * d.x + d.y * d.y;
    if len2 < 1e-18 {
        return false;
    }
    let pt = |i: usize| sk.point(i).unwrap_or_default();
    let near = |i: usize, j: usize| {
        let v = pt(i) - o;
        let t = (v.x * d.x + v.y * d.y) / len2;
        let foot = o + d * t;
        (foot * 2.0 - pt(i)).dist(pt(j))
    };
    near(a[0], b[1]) + near(a[1], b[0]) < near(a[0], b[0]) + near(a[1], b[1])
}

/// Symmetry about point `c`: two points, two circles/arcs (their centres, and equal radii) or two
/// lines (each end with the end of the other line nearest its mirror image). The constraints
/// (the construction lines show in the response's `created`).
fn symmetry_about_point(sk: &mut Sketch, p: &Value, c: usize, cmd: &str) -> Result<Vec<String>> {
    let ra = p.get("a").and_then(Value::as_str).ok_or_else(|| bad(cmd, "`a` must be a point or curve"))?;
    let rb = p.get("b").and_then(Value::as_str).ok_or_else(|| bad(cmd, "`b` must be a point or curve"))?;
    let rep = solve(&mut sk.clone());
    let order = ent(sk, ra).zip(ent(sk, rb));
    let pairs: Vec<(usize, usize)> = match (sk.resolve_point(ra), sk.resolve_point(rb)) {
        (Some(a), Some(b)) => vec![(a, b)],
        _ => {
            let ca = sk.curve_index(ra).ok_or_else(|| bad(cmd, format!("unknown entity `{ra}`")))?;
            let cb = sk.curve_index(rb).ok_or_else(|| bad(cmd, format!("unknown entity `{rb}`")))?;
            match (sk.curves.get(ca).map(|x| x.kind.clone()), sk.curves.get(cb).map(|x| x.kind.clone())) {
                (Some(CurveKind::Line { a: a0, b: a1 }), Some(CurveKind::Line { a: b0, b: b1 })) => {
                    let pc = sk.point(c).unwrap_or_default();
                    let mirror = |i: usize| pc * 2.0 - sk.point(i).unwrap_or_default();
                    let near = |i: usize, j: usize| mirror(i).dist(sk.point(j).unwrap_or_default());
                    if near(a0, b0) + near(a1, b1) <= near(a0, b1) + near(a1, b0) { vec![(a0, b0), (a1, b1)] } else { vec![(a0, b1), (a1, b0)] }
                }
                (Some(_), Some(_)) => {
                    let pa = round_center(sk, ca).ok_or_else(|| bad(cmd, "symmetry needs two lines or two circles/arcs"))?;
                    let pb = round_center(sk, cb).ok_or_else(|| bad(cmd, "symmetry needs two lines or two circles/arcs"))?;
                    let mut out = symmetry_pairs(sk, &[(pa, pb)], c, cmd)?;
                    out.push(add_c(sk, ConstraintKind::Equal { a: ca, b: cb })?);
                    if let Some((a, b)) = order {
                        apply_in_order(sk, &rep, &[a, Ent::Point(c)], b, cmd, &out)?;
                    }
                    return Ok(out);
                }
                _ => return Err(bad(cmd, "symmetry needs two points or two curves")),
            }
        }
    };
    let out = symmetry_pairs(sk, &pairs, c, cmd)?;
    // The first entity and the centre stay; the second mirrors onto it.
    if let Some((a, b)) = order {
        apply_in_order(sk, &rep, &[a, Ent::Point(c)], b, cmd, &out)?;
    }
    Ok(out)
}

fn symmetry_pairs(sk: &mut Sketch, pairs: &[(usize, usize)], c: usize, cmd: &str) -> Result<Vec<String>> {
    pairs.iter().map(|(a, b)| symmetric_about_point(sk, *a, *b, c, cmd)).collect()
}

fn round_center(sk: &Sketch, c: usize) -> Option<usize> {
    match sk.curves.get(c)?.kind {
        CurveKind::Circle { c, .. } | CurveKind::Arc { c, .. } => Some(c),
        _ => None,
    }
}

fn c_fix(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.constraint.fix";
    let p = &*super::sketch_3d::selected_points(s, p, cmd, &["entity", "entities"]);
    let want = bool_(p, "fixed");
    let mut refs = string_list(cmd, p, "entities")?;
    if let Some(e) = str_(p, "entity") {
        refs.insert(0, e.to_string());
    }
    if refs.is_empty() {
        return Err(bad(cmd, "`entity` or `entities` must name sketch points or curves"));
    }
    if let Some(reply) = super::sketch_3d::fix_3d(s, p, cmd, &refs, want)? {
        return Ok(reply);
    }
    let live_driven = measured_now(s);
    let (n, info) = edit(s, p, cmd, false, |sk, doc| {
        // Points and curves; a point is fixed by a Fix constraint, a curve by its flag (which
        // also holds its radius). Projected geometry is always fixed.
        let mut pts = Vec::new();
        let mut curves = Vec::new();
        for r in &refs {
            if let Some(i) = sk.resolve_point(r) {
                pts.push(i);
            } else {
                curves.push(sk.curve_index(r).ok_or_else(|| bad(cmd, format!("unknown entity `{r}`")))?);
            }
        }
        // Only projections (not text): say why nothing changes rather than nothing at all.
        let projection = |link: Option<&str>| link.and_then(|l| sk.link(l)).is_some_and(|l| l.kind != solidcraft_sketch::LinkKind::Text);
        let only_projected = pts.iter().all(|q| projection(sk.points.get(*q).and_then(|x| x.link.as_deref())))
            && curves.iter().all(|c| projection(sk.curves.get(*c).and_then(|x| x.link.as_deref())));
        let all_fixed = pts.iter().all(|q| *q == 0 || sk.point_locked(*q)) && curves.iter().all(|c| sk.curve_locked(*c));
        let fix = want.unwrap_or(!all_fixed);
        let mut n = 0;
        // A point placed by parameters is released where its expressions come to now, as plain
        // numbers (#16554).
        if !fix && pts.iter().any(|q| sk.points.get(*q).is_some_and(|x| x.exprs.is_some())) {
            doc.apply_point_values(&doc.param_values_with(live_driven.as_ref()).0, sk)?;
        }
        for q in pts {
            let Some(pt) = sk.points.get(q).filter(|pt| q != 0 && pt.link.is_none()) else { continue };
            let own = pt.fixed;
            let has = sk.constraints.iter().any(|c| c.kind == ConstraintKind::Fix { p: q });
            if fix && !own && !has {
                add_c(sk, ConstraintKind::Fix { p: q })?;
                n += 1;
            } else if !fix && (own || has) {
                // An equation curve's fit points are placed by its formulas at every solve.
                if let Some(eq) =
                    sk.equations.iter().find(|e| sk.curve_index(&e.curve).and_then(|ci| sk.curves.get(ci)).is_some_and(|c| c.kind.uses(q)))
                {
                    return Err(bad(
                        cmd,
                        format!(
                            "point `{}` is placed by the equation of curve `{}`, so it cannot be released; edit or delete the equation curve",
                            pt.id, eq.curve
                        ),
                    ));
                }
                // An offset output's points are placed by its source curves at every solve (#28023).
                let offset_curve = if pt.exprs.is_none() { sk.offset_pinned_point_curve(q).map(str::to_string) } else { None };
                if own
                    && !has
                    && let Some(curve) = &offset_curve
                {
                    return Err(bad(
                        cmd,
                        format!(
                            "point `{}` is placed by the offset of curve `{curve}`, so it cannot be released; use Break Offset Association to free it",
                            pt.id
                        ),
                    ));
                }
                if offset_curve.is_none()
                    && let Some(pt) = sk.points.get_mut(q)
                {
                    pt.fixed = false;
                    pt.exprs = None;
                }
                sk.constraints.retain(|c| c.kind != ConstraintKind::Fix { p: q });
                n += 1;
            }
        }
        for c in curves {
            let Some(cu) = sk.curves.get_mut(c) else { continue };
            if cu.link.is_some() {
                continue;
            }
            // A curve already as asked is not counted (nor is one listed twice).
            let mut changed = cu.fixed != fix;
            cu.fixed = fix;
            if !fix {
                let ids = cu.kind.point_ids();
                let held = sk.constraints.len();
                sk.constraints.retain(|k| !matches!(k.kind, ConstraintKind::Fix { p } if ids.contains(&p)));
                changed |= sk.constraints.len() != held;
            }
            if changed {
                n += 1;
            }
        }
        Ok(FixOutcome { fixed: fix, changed: n, note: only_projected.then(|| PROJECTED_FIXED.to_string()) })
    })?;
    reply(cmd, FixResult { result: n, sketch: info, param_warnings: Vec::new() })
}

// ---------------------------------------------------------------------------------------------
// Dimensions

pub(super) fn line_pts(sk: &Sketch, l: usize) -> Option<(Vec2, Vec2)> {
    match sk.curves.get(l)?.kind {
        CurveKind::Line { a, b } => Some((sk.point(a)?, sk.point(b)?)),
        _ => None,
    }
}

fn dimension(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.dimension";
    let tolerance: Option<ToleranceParam> = match p.get("tolerance").filter(|v| !v.is_null()) {
        Some(v) => Some(serde_json::from_value(v.clone()).map_err(|_| bad(cmd, "`tolerance` is {plus, minus}, {upper, lower} or {fit}"))?),
        None => None,
    };
    let made = dimension_result(s, p)?;
    if let Some(tolerance) = tolerance {
        if made.constraint.is_some() {
            return Err(bad(cmd, "a 3D sketch dimension takes no tolerance yet"));
        }
        // The dimension just placed is the sketch's last; a failure here restores the design.
        let (_, info) = edit_solve(s, p, cmd, false, |sk, doc| {
            let units = doc.units.clone();
            let c = sk.constraints.iter_mut().rev().find(|c| c.kind.is_dimension()).ok_or_else(|| bad(cmd, "the dimension was not stored"))?;
            let tol = tolerance_in(tolerance, c.kind.is_angle(), &units);
            check_annotation(c.role, Some(&tol), c.count, c.kind.is_angle()).map_err(|why| bad(cmd, why))?;
            c.tolerance = Some(tol);
            Ok(())
        })?;
        let mut made = made;
        if info.is_some() {
            made.sketch = info.and_then(|i| serde_json::to_value(i).ok()).unwrap_or(made.sketch);
        }
        return reply(cmd, made);
    }
    reply(cmd, made)
}

/// `sketch.dimension_tolerance`: a dimension's tolerance, role and count, set without its value.
fn dimension_tolerance(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.dimension_tolerance";
    let request: DimensionToleranceParams = crate::schema::read(cmd, p)?;
    let key = request.dimension.clone();
    let (result, _) = edit_solve(s, p, cmd, false, |sk, doc| {
        let units = doc.units.clone();
        if sk.wire_constraints.iter().any(|c| c.kind.is_dimension() && (c.id == key || c.param.as_deref() == Some(key.as_str()))) {
            return Err(bad(cmd, format!("`{key}` is a 3D dimension: 3D dimensions take no tolerance yet")));
        }
        let c = sk
            .constraints
            .iter_mut()
            .find(|c| c.kind.is_dimension() && (c.id == key || c.param.as_deref() == Some(key.as_str())))
            .ok_or_else(|| bad(cmd, format!("no dimension `{key}` in this sketch")))?;
        let is_angle = c.kind.is_angle();
        let before = (c.tolerance.clone(), c.role, c.count);
        if let Some(tolerance) = request.tolerance {
            c.tolerance = tolerance.map(|t| tolerance_in(t, is_angle, &units));
        }
        if let Some(role) = request.role {
            c.role = match role {
                RoleParam::Normal => DimensionRole::Normal,
                RoleParam::Auxiliary => DimensionRole::Auxiliary,
                RoleParam::Exact => DimensionRole::Exact,
            };
        }
        if let Some(count) = request.count {
            c.count = count;
        }
        check_annotation(c.role, c.tolerance.as_ref(), c.count, is_angle).map_err(|why| bad(cmd, why))?;
        let role = match c.role {
            DimensionRole::Normal => RoleParam::Normal,
            DimensionRole::Auxiliary => RoleParam::Auxiliary,
            DimensionRole::Exact => RoleParam::Exact,
        };
        Ok(DimensionToleranceResult {
            dimension: c.id.clone(),
            tolerance: c.tolerance.as_ref().and_then(|t| serde_json::to_value(t).ok()),
            role,
            count: c.count,
            changed: before != (c.tolerance.clone(), c.role, c.count),
        })
    })?;
    reply(cmd, result)
}

/// Origin, construction and sketch axes can all serve as the reference in a two-line dimension.
fn dimension_axis(sk: &Sketch, i: usize) -> bool {
    use solidcraft_sketch::LinkSource;
    sk.curves
        .get(i)
        .and_then(|c| c.link.as_deref())
        .and_then(|l| sk.link(l))
        .is_some_and(|l| matches!(l.source, LinkSource::Axis { .. } | LinkSource::ConstructionAxis { .. } | LinkSource::SketchAxis { .. }))
}

/// For a taper the sign chooses the side of the axis. Neither the text position nor the
/// direction in which either line was drawn should select the supplementary angle.
pub(super) fn taper_angle(sk: &Sketch, a: usize, b: usize) -> Result<(ConstraintKind, f64)> {
    let reference = |i: usize| sk.curves.get(i).map(|c| (dimension_axis(sk, i), c.centerline, c.construction));
    let (a, b) = if reference(b) > reference(a) { (b, a) } else { (a, b) };
    // Ask the sketch for the acute sector, keeping the reference first even for a clockwise turn.
    for flip in [false, true] {
        for (from, to, sign) in [(a, b, 1.0), (b, a, -1.0)] {
            let sector = ConstraintKind::Angle { a: from, b: to, value: 0.0, flip };
            if let Some(angle) = solidcraft_sketch::measure_dimension(sk, &sector)
                && angle <= std::f64::consts::FRAC_PI_2
            {
                let value = sign * angle;
                return Ok((ConstraintKind::Angle { a, b, value, flip }, value));
            }
        }
    }
    Err(bad("sketch.dimension", "cannot measure the taper angle"))
}

/// [`dimension`]'s reply, as the typed value the output schema describes.
fn dimension_result(s: &mut Session, p: &Value) -> Result<DimensionResult> {
    let cmd = "sketch.dimension";
    let p = &*super::sketch_3d::selected_points(s, p, cmd, &["entities"]);
    if let Some(reply) = super::sketch_3d::dimension_3d(s, p, cmd)? {
        return Ok(reply);
    }
    // A dimension may measure model geometry (#7912): an `{edge: [x,y,z], body?}` or a
    // `{vertex: [x,y,z], body?}` among its entities is projected into the sketch first, as
    // `sketch.project` does, and stands for the projected curve (or point) there.
    let asked = p.get("entities");
    let p = &super::sketch_project::project_entities(s, p, cmd)?;
    let ents = string_list(cmd, p, "entities")?;
    if ents.is_empty() || ents.len() > 2 {
        return Err(bad(cmd, "`entities` must list one or two sketch entities"));
    }
    let ty = str_(p, "type").unwrap_or("auto").to_ascii_lowercase();
    let ty = match (ty.as_str(), str_(p, "orientation").map(str::to_ascii_lowercase).as_deref()) {
        ("distance" | "auto", Some("aligned")) => "distance".to_string(),
        ("distance" | "auto", Some("horizontal")) => "horizontal".to_string(),
        ("distance" | "auto", Some("vertical")) => "vertical".to_string(),
        ("aligned" | "offset", _) => "distance".to_string(),
        ("distance_x", _) => "horizontal".to_string(),
        ("distance_y", _) => "vertical".to_string(),
        _ => ty,
    };
    // The model's optional-value compatibility stays untouched. A sheet value,
    // when explicitly supplied, must parse: an overlong/invalid expression must
    // not silently become an omitted value and drive the current measurement.
    let taper = !s.sheet_sketching() && str_(p, "value").is_some_and(|v| v.contains(':'));
    let value = if taper {
        let ratio = req_expr(cmd, p, "value")?;
        let definition = solidcraft_doc::expr::definition(&ratio);
        let angle = solidcraft_doc::expr::diametral_taper_expression(definition.map_or(ratio.as_str(), |(_, rhs)| rhs))
            .ok_or_else(|| bad(cmd, "enter a nonzero diameter change and a positive axial run, such as 1:10 or -1:10"))?;
        Some(match definition {
            Some((name, _)) => format!("{name} = {angle}").into(),
            None => angle.into(),
        })
    } else if s.sheet_sketching() && p.get("value").is_some() {
        Some(req_expr(cmd, p, "value")?)
    } else {
        expr(p, "value")
    };
    if let Some(e) = &value {
        crate::cmd::features::typed(e.as_str()).map_err(|why| bad(cmd, format!("value: {why}")))?;
    }
    let text_at = p.get("text_at").and_then(vec2);
    // An explicit offset that does not parse is refused, never read as left out.
    let text_offset = crate::params::opt_vec2(cmd, p, "text_offset")?;
    let mut driven = bool_(p, "driven").unwrap_or(false);
    let driven_name = str_(p, "name").map(str::trim).filter(|n| !n.is_empty()).map(str::to_string);
    // On an annotation plane every dimension measures the model and never drives it (RFC 0025).
    if !s.sheet_sketching() && sketch_store::target(s, p, cmd).is_ok_and(|id| sketch_store::is_annotation(s, id)) {
        if value.is_some() || driven_name.is_some() {
            return Err(bad(cmd, "a dimension on an annotation plane measures the model: it takes no value and defines no parameter"));
        }
        driven = true;
    }
    // Sheet dimensions have their own authored paper expression and never define
    // a parameter on the source model. Reference dimensions remain value-less.
    let on_sheet = s.sheet_sketching();
    if on_sheet && driven && value.is_some() {
        return Err(bad(cmd, "a sheet sketch reference dimension cannot define or take a value"));
    }
    if on_sheet && driven_name.is_some() {
        return Err(bad(cmd, "a sheet sketch dimension cannot define a parameter"));
    }
    if on_sheet && bool_(p, "scale_sketch").unwrap_or(false) {
        return Err(bad(cmd, "scaling a sheet sketch through a dimension is not supported"));
    }
    if on_sheet && value.as_ref().is_some_and(|v| solidcraft_doc::expr::definition(v.as_str()).is_some()) {
        return Err(bad(cmd, "a sheet dimension cannot define source parameters; use a paper expression or a read-only source parameter"));
    }
    if on_sheet && !driven && str_(p, "if_redundant").is_some() {
        return Err(bad(cmd, "sheet sketch driving dimensions do not support automatic reference fallback"));
    }
    // `name = expression` defines the user parameter `name` and dimensions with it (#2916).
    let (defines, value) = match value.as_ref().and_then(|v| solidcraft_doc::expr::definition(v.as_str())) {
        Some((name, rhs)) => {
            if rhs.is_empty() {
                return Err(bad(cmd, format!("value: `{name} =` needs a value after the `=`")));
            }
            if driven {
                return Err(bad(cmd, format!("value: a driven dimension has no value, so it cannot define `{name}`")));
            }
            (Some((name.to_string(), rhs.to_string())), Some(solidcraft_doc::expr::Expr::new(name)))
        }
        None => (None, value),
    };
    let scale_sketch = bool_(p, "scale_sketch").unwrap_or(false);
    let scale_about_origin = bool_(p, "scale_about_origin").unwrap_or(false);
    let previous_axis = str_(p, "previous_axis").map(str::to_ascii_lowercase);
    // The circles or arcs measured to their far edge, the side that faces away from the other
    // entity (#26202). The Dimension tool names the ones clicked on that side. A model edge is
    // named as `entities` names it, and stands for the same projected curve.
    let far_ids: Vec<String> = match p.get("far") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(list)) => list
            .iter()
            .map(|v| match v.as_str() {
                Some(id) => Ok(id.to_string()),
                None if super::sketch_project::model_ref(v) => asked
                    .and_then(Value::as_array)
                    .and_then(|asked| asked.iter().position(|e| e == v))
                    .and_then(|i| ents.get(i).cloned())
                    .ok_or_else(|| bad(cmd, format!("`far` names {}, which is not one of the `entities`", crate::params::json_brief(v)))),
                None => Err(bad(cmd, FAR_FORM)),
            })
            .collect::<Result<_>>()?,
        Some(_) => return Err(bad(cmd, FAR_FORM)),
    };
    if let Some(stray) = far_ids.iter().find(|id| !ents.contains(*id)) {
        return Err(bad(cmd, format!("`far` names `{stray}`, which is not one of the `entities`")));
    }
    let half_axes = match p.get("half_axes") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`half_axes` must be true or false")),
    };
    let mut axis = None;
    let mut scaled = None;
    let mut before = None;
    let (mut residual, mut new_id) = (None, String::new());
    let start = s.doc.clone();
    let live_driven = (!s.model.results.is_empty()).then(|| s.model.state().driven_params());
    let ((param, kind_name, current), info) = edit(s, p, cmd, true, |sk, doc| {
        before = Some(freedom_now(sk));
        let ents: Vec<String> = ents
            .iter()
            .map(|r| -> Result<String> {
                if sk.curve_index(r).is_none()
                    && matches!(r.as_str(), "x" | "y")
                    && let Some(id) = sk.sketch_axis_line(r)?.and_then(|c| sk.curves.get(c)).map(|cu| cu.id.clone())
                {
                    return Ok(id);
                }
                Ok(r.clone())
            })
            .collect::<Result<_>>()?;
        let mut ent = |r: &str| -> Result<(Option<usize>, Option<usize>)> {
            if let Some(c) = sk.curve_index(r) {
                return Ok((None, Some(c)));
            }
            if let Some(q) = sk.resolve_point(r) {
                return Ok((Some(q), None));
            }
            if let Some(line) = r.strip_prefix("mid:") {
                let l = sk.curve_index(line).ok_or_else(|| bad(cmd, format!("unknown sketch line `{line}`")))?;
                if line_pts(sk, l).is_none() {
                    return Err(bad(cmd, "a midpoint reference needs a line"));
                }
                return Ok((Some(AlignmentTarget::Midpoint(l).materialize(sk, cmd)?), None));
            }
            Err(bad(cmd, format!("unknown sketch entity `{r}`")))
        };
        let e0 = ent(ents.first().map(String::as_str).unwrap_or(""))?;
        let e1 = match ents.get(1) {
            Some(r) => Some(ent(r)?),
            None => None,
        };
        let is_line = |c: usize| matches!(sk.curves.get(c).map(|c| &c.kind), Some(CurveKind::Line { .. }));
        let is_circle = |c: usize| matches!(sk.curves.get(c).map(|c| &c.kind), Some(CurveKind::Circle { .. }));
        let is_round = |c: usize| matches!(sk.curves.get(c).map(|c| &c.kind), Some(CurveKind::Circle { .. } | CurveKind::Arc { .. }));
        let far = |c: usize| far_ids.iter().any(|id| sk.curve_index(id) == Some(c));
        // Every id `far` names is a circle or arc: a line or a point has no far edge.
        if let Some(id) = far_ids.iter().find(|id| !sk.curve_index(id).is_some_and(is_round)) {
            return Err(bad(cmd, format!("`far` names `{id}`, which is not a circle or arc")));
        }
        // Whether the dimension chosen below goes to a far edge `far` names.
        let mut far_taken = false;
        // The other reading of an angle between two lines (see below).
        let mut alt: Option<(ConstraintKind, f64)> = None;
        // A free line measured to a linked one (an origin axis, a projected edge): (line, link).
        let mut keep_parallel: Option<(usize, usize)> = None;
        let (mut k, mut cur): (ConstraintKind, f64) = match (e0, e1) {
            ((None, Some(c)), None) if ty == "sweep" => {
                let angle = arc_len(sk, c).zip(sk.radius(c)).map(|(len, r)| len / r).ok_or_else(|| bad(cmd, "sweep needs an arc"))?;
                let angle = if sk.curves.get(c).is_some_and(|c| c.reversed) { -angle } else { angle };
                (ConstraintKind::ArcSweep { c, value: angle }, angle)
            }
            ((None, Some(c)), None) if is_line(c) => {
                let (a, b) = line_pts(sk, c).unwrap_or_default();
                // An ellipse's axis is a construction axis, not a free line: its length, the
                // whole axis, wherever the text is.
                let ty = if ty == "auto" && sk.is_ellipse_axis(c) { "length" } else { ty.as_str() };
                match auto_orientation(ty, a, b, text_at) {
                    "angle" => {
                        let angle = (b - a).angle();
                        (ConstraintKind::LineAngle { l: c, value: angle }, angle)
                    }
                    "horizontal" => {
                        (ConstraintKind::DistanceX { p: line_ends(sk, c).0, q: line_ends(sk, c).1, value: (b.x - a.x).abs() }, (b.x - a.x).abs())
                    }
                    "vertical" => {
                        (ConstraintKind::DistanceY { p: line_ends(sk, c).0, q: line_ends(sk, c).1, value: (b.y - a.y).abs() }, (b.y - a.y).abs())
                    }
                    _ => (ConstraintKind::Length { l: c, value: a.dist(b) }, a.dist(b)),
                }
            }
            ((None, Some(c)), None) if ty == "arc_length" || ty == "arclength" => {
                let len = arc_len(sk, c).ok_or_else(|| bad(cmd, "arc length needs an arc"))?;
                (ConstraintKind::ArcLength { c, value: len }, len)
            }
            ((None, Some(c)), None) if matches!(sk.curves.get(c).map(|x| &x.kind), Some(CurveKind::Ellipse { .. })) => {
                // Ellipse: the major radius is the centre–axis-end distance, the minor its own.
                let Some(CurveKind::Ellipse { c: cp, m, r }) = sk.curves.get(c).map(|x| x.kind.clone()) else {
                    return Err(bad(cmd, "ellipse"));
                };
                // A half-axis, chosen by where the text is: the distance from the centre to an
                // axis end (the ellipse's own major end when its major axis is gone), or the
                // minor radius when its minor axis is gone or it never had one.
                if matches!(ty.as_str(), "major" | "minor") || (ty == "auto" && half_axes) {
                    let (major, minor) = sk.ellipse_axis_lines(c).unwrap_or((None, None));
                    let ends = (m, major.map(|(_, m2)| m2), minor.map(|(_, n1, n2)| [n1, n2]));
                    // With one half-axis already held, the other is the only one left to guess.
                    let ty = match (ty.as_str(), half_axes_held(sk, c, cp, m, major, minor)) {
                        ("auto", (true, false)) => "minor".to_string(),
                        ("auto", (false, true)) => "major".to_string(),
                        _ => ty.clone(),
                    };
                    let (which, end) = ellipse_half_axis(sk, cp, ends, r, &ty, text_at, previous_axis.as_deref());
                    axis = Some(which);
                    match end {
                        Some(end) => {
                            let d = sk.point(cp).zip(sk.point(end)).map(|(a, b)| a.dist(b)).unwrap_or(0.0);
                            (ConstraintKind::Distance { p: cp, q: end, value: d }, d)
                        }
                        None => (ConstraintKind::Radius { c, value: r }, r),
                    }
                } else {
                    (ConstraintKind::Radius { c, value: r }, r)
                }
            }
            ((None, Some(c)), None) => {
                let r = sk.round_radius(c).ok_or_else(|| bad(cmd, "cannot dimension that curve"))?;
                let diameter = ty == "diameter" || (ty != "radius" && is_circle(c));
                if diameter { (ConstraintKind::Diameter { c, value: 2.0 * r }, 2.0 * r) } else { (ConstraintKind::Radius { c, value: r }, r) }
            }
            ((Some(a), None), Some((Some(b), None))) => {
                let (pa, pb) = (sk.point(a).unwrap_or_default(), sk.point(b).unwrap_or_default());
                let orientation = if ents.iter().all(|id| id.starts_with("mid:")) {
                    midpoint_orientation(&ty, pa, pb, text_at)
                } else {
                    auto_orientation(&ty, pa, pb, text_at)
                };
                match orientation {
                    "horizontal" => (ConstraintKind::DistanceX { p: a, q: b, value: (pb.x - pa.x).abs() }, (pb.x - pa.x).abs()),
                    "vertical" => (ConstraintKind::DistanceY { p: a, q: b, value: (pb.y - pa.y).abs() }, (pb.y - pa.y).abs()),
                    _ => (ConstraintKind::Distance { p: a, q: b, value: pa.dist(pb) }, pa.dist(pb)),
                }
            }
            ((Some(q), None), Some((None, Some(l)))) | ((None, Some(l)), Some((Some(q), None))) if is_line(l) => {
                let (a, b) = line_pts(sk, l).unwrap_or_default();
                let pq = sk.point(q).unwrap_or_default();
                let d = (b - a).normalized().map(|d| d.cross(pq - a).abs()).unwrap_or(0.0);
                if diameter_about(sk, l, &ty) {
                    (ConstraintKind::LinearDiameter { p: q, l, value: 2.0 * d }, 2.0 * d)
                } else {
                    (ConstraintKind::PointLineDistance { p: q, l, value: d }, d)
                }
            }
            // An arc and one of its own end points (or a point on that end): its length (#754).
            ((Some(q), None), Some((None, Some(c)))) | ((None, Some(c)), Some((Some(q), None))) if arc_end(sk, c, q) => {
                let len = arc_len(sk, c).ok_or_else(|| bad(cmd, "arc length needs an arc"))?;
                (ConstraintKind::ArcLength { c, value: len }, len)
            }
            ((None, Some(a)), Some((None, Some(b)))) if ty == "overall_length" => {
                let current = sk
                    .center(a)
                    .zip(sk.center(b))
                    .zip(sk.radius(a).zip(sk.radius(b)))
                    .map(|((ca, cb), (ra, rb))| ca.dist(cb) + ra + rb)
                    .ok_or_else(|| bad(cmd, "overall slot length needs two arc caps"))?;
                (ConstraintKind::SlotOverallLength { a, b, value: current }, current)
            }
            ((None, Some(a)), Some((None, Some(b)))) if is_line(a) && is_line(b) => {
                let (a0, a1) = line_pts(sk, a).unwrap_or_default();
                let (b0, b1) = line_pts(sk, b).unwrap_or_default();
                let (da, db) = (a1 - a0, b1 - b0);
                if taper {
                    taper_angle(sk, a, b)?
                } else if da.cross(db).abs() < 1e-9 * da.len() * db.len() && ty != "angle" {
                    // Parallel lines: distance between them (a diameter about a centerline).
                    // The reference is a centerline, else an origin or sketch axis in either pick
                    // order, so the free line is the one kept parallel to it. Other linked lines
                    // (a projected edge) keep the pick order and get no Parallel.
                    let linked = |c: usize| sk.curves.get(c).is_some_and(|c| c.link.is_some());
                    let axis = |c| dimension_axis(sk, c);
                    // A centerline comes first, then an axis, whichever was picked first.
                    let centerline = |c: usize| sk.curves.get(c).is_some_and(|c| c.centerline);
                    let a_ref = centerline(a) || (!centerline(b) && axis(a) && !linked(b));
                    let (a, b, b0) = if a_ref { (a, b, b0) } else { (b, a, a0) };
                    let (bq, _) = line_ends(sk, b);
                    let (a0, a1) = line_pts(sk, a).unwrap_or_default();
                    let d = (a1 - a0).normalized().map(|d| d.cross(b0 - a0).abs()).unwrap_or(0.0);
                    if diameter_about(sk, a, &ty) {
                        (ConstraintKind::LinearDiameter { p: bq, l: a, value: 2.0 * d }, 2.0 * d)
                    } else {
                        if axis(a) && !linked(b) {
                            keep_parallel = Some((b, a));
                        }
                        (ConstraintKind::PointLineDistance { p: bq, l: a, value: d }, d)
                    }
                } else {
                    match (text_at, angle_from_shared_end(a, b, (a0, a1), (b0, b1))) {
                        (Some(t), _) => angle_by_sector(a, b, (a0, a1), (b0, b1), t).ok_or_else(|| bad(cmd, "cannot place that angle"))?,
                        // Two lines from one point (two radii, a corner) measure the angle
                        // between them, from that point towards their other ends (#2724).
                        (None, Some((between, supplement))) => {
                            alt = Some(supplement);
                            between
                        }
                        (None, None) => {
                            let mut ang = da.cross(db).det_atan2(da.dot(db));
                            let (mut ka, mut kb) = (a, b);
                            if ang < 0.0 {
                                ang = -ang;
                                std::mem::swap(&mut ka, &mut kb);
                            }
                            // Two lines make two angles, θ and 180° − θ, whichever way they were
                            // drawn: the acute one unless the value asks for the other.
                            let direct = (ConstraintKind::Angle { a: ka, b: kb, value: ang, flip: false }, ang);
                            let supplement =
                                (ConstraintKind::Angle { a: kb, b: ka, value: std::f64::consts::PI - ang, flip: true }, std::f64::consts::PI - ang);
                            let (acute, obtuse) = if ang <= std::f64::consts::FRAC_PI_2 { (direct, supplement) } else { (supplement, direct) };
                            alt = Some(obtuse);
                            acute
                        }
                    }
                }
            }
            // A line and a circle or arc: the distance from the line to its edge (#1803), or to
            // its far edge, the side that faces away from the line (#26202).
            ((None, Some(l)), Some((None, Some(c)))) | ((None, Some(c)), Some((None, Some(l)))) if is_line(l) && is_round(c) => {
                let (a, b) = line_pts(sk, l).unwrap_or_default();
                let (centre, r) = sk.center(c).zip(sk.radius(c)).ok_or_else(|| bad(cmd, "cannot dimension that curve"))?;
                let d = (b - a).normalized().map(|u| u.cross(centre - a).abs()).ok_or_else(|| bad(cmd, "that line has no length"))?;
                if far(c) {
                    far_taken = true;
                    (ConstraintKind::LineCircleDistance { l, c, value: d + r, inside: false, far: true }, d + r)
                } else {
                    // A line that cuts the circle measures how far its edge reaches past the line.
                    let inside = d < r;
                    let gap = (d - r).abs();
                    (ConstraintKind::LineCircleDistance { l, c, value: gap, inside, far: false }, gap)
                }
            }
            // A point and a circle or arc: the distance from the point to its edge, along the
            // radius through the point (#4064), or with `far` to its far edge, across the centre.
            // Either measures along x or y as `type` says, or with auto as where the text is
            // says, by the rule two points follow.
            ((Some(q), None), Some((None, Some(c)))) | ((None, Some(c)), Some((Some(q), None))) if is_round(c) => {
                let own_centre = matches!(sk.curves.get(c).map(|x| &x.kind), Some(CurveKind::Circle { c: centre, .. } | CurveKind::Arc { c: centre, .. }) if *centre == q);
                if own_centre {
                    return Err(bad(cmd, "that point is the circle's own centre: dimension its radius or diameter instead"));
                }
                let (centre, r) = sk.center(c).zip(sk.radius(c)).ok_or_else(|| bad(cmd, "cannot dimension that curve"))?;
                let at = sk.point(q).unwrap_or_default();
                let far = far(c);
                far_taken = far;
                let axis = match (ty.as_str(), text_at) {
                    ("horizontal", _) => LinearAxis::Horizontal,
                    ("vertical", _) => LinearAxis::Vertical,
                    ("auto", Some(t)) => {
                        let aligned = ConstraintKind::PointCircleDistance { p: q, c, value: 0.0, inside: false, far, axis: LinearAxis::Aligned };
                        solidcraft_sketch::circles_axis(sk, &aligned, t)
                    }
                    _ => LinearAxis::Aligned,
                };
                let d = cad_geom::sketch::apart_along(centre, at, axis.dir()).0;
                // A point within the circle, or within its reach along the axis, measures how far
                // inside its near edge it lies.
                let inside = !far && d < r;
                let gap = cad_geom::sketch::circle_edge_gap(d, r, inside, far);
                (ConstraintKind::PointCircleDistance { p: q, c, value: gap, inside, far, axis }, gap)
            }
            // Two circles or arcs: the gap between their edges, how far they overlap, or the
            // narrowest gap between the inner one and the outer one, as they lie now (#4064). A
            // circle `far` names is measured to its far edge, the side that faces away from the
            // other one: both far edges give the overall extent of the two (#26202). Any of these
            // measures along x or y as `type` says, or with auto as where the text is says, by the
            // rule two points follow ([`solidcraft_sketch::circles_axis`]).
            ((None, Some(a)), Some((None, Some(b)))) if is_round(a) && is_round(b) => {
                if a == b {
                    return Err(bad(cmd, "pick two different circles or arcs"));
                }
                let round = |c: usize| sk.center(c).zip(sk.radius(c)).ok_or_else(|| bad(cmd, "cannot dimension that curve"));
                let ((ca, ra), (cb, rb)) = (round(a)?, round(b)?);
                let apart = |axis: LinearAxis| cad_geom::sketch::apart_along(ca, cb, axis.dir()).0;
                let inside = |d: f64| d + ra.min(rb) <= ra.max(rb);
                let (far_a, far_b) = (far(a), far(b));
                far_taken = far_a || far_b;
                // One inside the other, a far edge measures nothing their gap does not.
                if far_taken && inside(apart(LinearAxis::Aligned)) {
                    return Err(bad(cmd, "`far` needs two circles or arcs that do not lie one inside the other"));
                }
                let axis = match (ty.as_str(), text_at) {
                    ("horizontal", _) => LinearAxis::Horizontal,
                    ("vertical", _) => LinearAxis::Vertical,
                    ("auto", Some(t)) => {
                        let circles = TwoCircles::picked(apart(LinearAxis::Aligned), ra, rb, far_a, far_b);
                        let aligned = ConstraintKind::CircleCircleDistance { a, b, value: 0.0, circles, axis: LinearAxis::Aligned };
                        let axis = solidcraft_sketch::circles_axis(sk, &aligned, t);
                        // Where the circles lie one inside the other along that axis, a far edge
                        // stays aligned rather than refuse the place; near edges stay aligned where
                        // along that axis they would cross or nest, so the gap picked keeps its
                        // meaning. An explicit horizontal or vertical measures that overlap.
                        let changes = |axis: LinearAxis| TwoCircles::of(apart(axis), ra, rb) != TwoCircles::of(apart(LinearAxis::Aligned), ra, rb);
                        let near_changes = !far_taken && !slot_caps(sk, a, b) && changes(axis);
                        if (far_taken && inside(apart(axis))) || near_changes { LinearAxis::Aligned } else { axis }
                    }
                    _ => LinearAxis::Aligned,
                };
                let d = apart(axis);
                if far_taken && inside(d) {
                    return Err(bad(cmd, "`far` needs two circles or arcs that do not lie one inside the other along the dimension"));
                }
                let caps = matches!(ty.as_str(), "auto" | "distance" | "horizontal" | "vertical") && slot_caps(sk, a, b);
                // A slot's two arc caps, both to their outer edges: the slot's overall length.
                if caps && far_a && far_b && axis.is_aligned() {
                    let overall = d + ra + rb;
                    (ConstraintKind::SlotOverallLength { a, b, value: overall }, overall)
                }
                // A slot's two arc caps: the centre-to-centre distance (the slot's length), not
                // the gap between the inner edges (#7464).
                else if caps && !far_a && !far_b {
                    let centre = |c: usize| match sk.curves.get(c).map(|x| &x.kind) {
                        Some(CurveKind::Arc { c, .. }) => Some(*c),
                        _ => None,
                    };
                    let (pa, pb) = centre(a).zip(centre(b)).ok_or_else(|| bad(cmd, "cannot dimension that curve"))?;
                    match axis {
                        LinearAxis::Aligned => (ConstraintKind::Distance { p: pa, q: pb, value: d }, d),
                        LinearAxis::Horizontal => (ConstraintKind::DistanceX { p: pa, q: pb, value: d }, d),
                        LinearAxis::Vertical => (ConstraintKind::DistanceY { p: pa, q: pb, value: d }, d),
                    }
                } else {
                    let circles = TwoCircles::picked(d, ra, rb, far_a, far_b);
                    let gap = circles.gap(d, ra, rb).max(0.0);
                    (ConstraintKind::CircleCircleDistance { a, b, value: gap, circles, axis }, gap)
                }
            }
            _ => return Err(bad(cmd, "cannot dimension that combination of entities")),
        };
        if !far_ids.is_empty() && !far_taken {
            return Err(bad(cmd, "`far` takes a circle or arc measured from a point, a line or another circle or arc"));
        }
        let is_angle = k.is_angle();
        if taper && (driven || !matches!(k, ConstraintKind::Angle { .. }) || !matches!(ty.as_str(), "angle" | "auto")) {
            return Err(bad(cmd, "a diameter taper needs a driving angle between two lines"));
        }
        // Projected geometry is sized by its source: a dimension on it alone can only measure.
        if !driven && only_projections(sk, &k) {
            if !str_(p, "if_redundant").is_some_and(|m| m.eq_ignore_ascii_case("driven")) {
                return Err(bad(
                    cmd,
                    "that dimension measures only projected geometry, which its source sizes; add it as a driven (reference) dimension with driven: true",
                ));
            }
            if let Some((name, _)) = &defines {
                return Err(bad(cmd, format!("value: a dimension on projected geometry only measures, so it cannot define `{name}`")));
            }
            driven = true;
        }
        // A closed group already holds its own sizes: with `if_redundant: "driven"`, a dimension
        // wholly inside one at its current size measures it.
        if !driven
            && defines.is_none()
            && p.get("value").is_none_or(Value::is_null)
            && str_(p, "if_redundant").is_some_and(|m| m.eq_ignore_ascii_case("driven"))
            && sk.locks_a_closed_group(&k)
        {
            driven = true;
        }
        if driven {
            let dname = if let Some(n) = driven_name.as_deref() {
                if let Some(why) = doc.flat_parameter_name_problem(n) {
                    return Err(bad(cmd, format!("name: {why}")));
                }
                if doc.param(n).is_some()
                    || doc.text_param(n).is_some()
                    || doc.is_driven_param(n)
                    || doc.features.iter().any(|f| f.param_names.iter().any(|x| x == n))
                {
                    return Err(bad(cmd, format!("name: there is already a parameter `{n}`")));
                }
                Some(n.to_string())
            } else {
                None
            };
            // A reference dimension: measures; with `name`, exposes its value as a read-only parameter (#14426).
            let name = k.name();
            let id = sk.add_constraint(k, None)?;
            new_id = id.clone();
            place_text(sk, &id, text_at, text_offset);
            if let Some(c) = sk.constraints.iter_mut().find(|c| c.id == id) {
                c.driven = true;
                c.driven_param = dname.clone();
            }
            before = None;
            return Ok((dname.unwrap_or_default(), name, measured(is_angle, cur)));
        }
        // With no value, the dimension restates what it measures, in the design's units (#3812).
        let (unit, default_expr) = if is_angle {
            ("deg".into(), format!("{} deg", round6(cur.to_degrees())))
        } else if on_sheet {
            ("mm".into(), format!("{} mm", round6(cur)))
        } else {
            doc.design_length(cur)
        };
        let kind = if is_angle { Kind::Angle } else { Kind::Length };
        if on_sheet {
            let authored = value.as_ref().map(|v| v.as_str().to_string()).unwrap_or(default_expr);
            if authored.len() > 4096 || authored.trim().is_empty() || authored.chars().any(char::is_control) {
                return Err(bad(cmd, "sheet dimension expression must be nonempty, at most 4096 bytes and contain no controls"));
            }
            // eval uses paper-mm / degree defaults, not the model's display units.
            // Source names are read-only; the same authored expression is persisted
            // on the sheet dimension and re-resolved whenever the drawing is read.
            let wanted = crate::cmd::features::typed_value(doc, &authored, kind).map_err(|e| bad(cmd, format!("value: {e}")))?;
            if let Some((alternate, alternate_value)) = alt
                && (wanted - alternate_value).abs() < (wanted - cur).abs()
            {
                k = alternate;
            }
            k.set_value(wanted);
            let name = k.name();
            let id = sk.add_constraint(k, Some(authored.clone()))?;
            place_text(sk, &id, text_at, text_offset);
            return Ok((authored, name, measured(is_angle, cur)));
        }
        if let Some((name, rhs)) = &defines {
            // The new user parameter reads a bare number as the dimension would (the design's
            // unit for a length, degrees for an angle), and carries that unit.
            if doc.param(name).is_some() {
                return Err(bad(cmd, format!("value: there is already a parameter `{name}`: type `{name}` to use it, or change it in Parameters")));
            }
            let rhs = doc.with_design_unit(rhs, kind);
            let unit = if is_angle { "deg".to_string() } else { solidcraft_doc::expr::length_unit_or_mm(&doc.units).to_string() };
            doc.add_user_param(name, &rhs, Some(&unit), None).map_err(|e| bad(cmd, format!("value: {e}")))?;
        }
        let e = value.as_ref().map(|e| doc.with_design_unit(e, kind)).unwrap_or(default_expr);
        let pname = doc.new_model_param(&e, &unit)?;
        // The value must evaluate.
        let (vals, errs) = doc.param_values_with(live_driven.as_ref());
        if let Some(err) = errs.get(&pname) {
            return Err(bad(cmd, format!("value: {err}")));
        }
        // An angle between two lines dimensions whichever of its two readings is nearer the value.
        if let (Some((ka, ca)), Some(want)) = (alt, vals.get(&pname).and_then(|v| v.to_kind(Kind::Angle).ok()))
            && (want - ca).abs() < (want - cur).abs()
        {
            (k, cur) = (ka, ca);
        }
        // How far the value is from what the geometry measures now: zero for a dimension that
        // only restates what the sketch already has.
        let mut want = vals.get(&pname).and_then(|v| v.to_kind(if is_angle { Kind::Angle } else { Kind::Length }).ok());
        // A negative linear offset flips to the opposite side of the reference and keeps its magnitude.
        if !is_angle
            && let Some(w) = want
            && w < 0.0
            && sk.flip_for_negative_dimension(&k, -w)
        {
            let flipped_expr = if solidcraft_doc::expr::references(&e).is_empty() {
                doc.design_length(-w).1
            } else {
                format!("-({})", solidcraft_doc::expr::without_formula_marker(&e))
            };
            doc.change_param(&pname, &flipped_expr, None, None)?;
            want = Some(-w);
        }
        residual = want.map(|w| (w - cur).abs()).filter(|r| r.is_finite());
        // The first length dimension of a sketch with nothing sized yet scales it (#1365).
        // A sketch axis can also be measured by its fixed endpoints. In that case, only use
        // the scaled sketch if it satisfies the dimension with those endpoints left in place.
        if scale_sketch
            && !is_angle
            && let Some(want) = want
            && let Some(factor) = Some(want / cur).filter(|f| f.is_finite() && (f - 1.0).abs() > 1e-9)
        {
            if let Some(big) = sk.scaled_for_first_dimension(factor, &k, scale_about_origin).filter(|big| {
                sk.links.is_empty()
                    || solidcraft_sketch::measure_dimension(big, &k).is_some_and(|v| (v - want).abs() <= solidcraft_sketch::CONSISTENT)
            }) {
                *sk = big;
                scaled = Some(factor);
                residual = Some(0.0);
            } else if let Some(sized) = sk.lone_circle_sized_for_first_dimension(factor, &k) {
                // A lone circle's radius or diameter changes only its radius (#11438), seeded
                // here so even a size far from the drawn one solves with the centre in place.
                *sk = sized;
                residual = Some(0.0);
            }
        }
        let name = k.name();
        let id = sk.add_constraint(k, Some(pname.clone()))?;
        new_id = id.clone();
        if taper {
            sk.diametral_tapers.insert(id.clone());
        }
        // The distance holds one end of the line; it stays parallel to the linked line so the
        // whole line keeps that distance, unless something already sets its direction.
        if let Some((l, r)) = keep_parallel
            && !direction_fixed(sk, l)
        {
            sk.add_constraint(ConstraintKind::Parallel { a: l, b: r }, None)?;
        }
        place_text(sk, &id, text_at, text_offset);
        Ok((pname, name, measured(is_angle, cur)))
    })?;
    // Report what the dimension measures once the sketch is solved, not the geometry before.
    // The model-only lookup cannot inspect the drawing-owned sketch.
    let current = if on_sheet {
        let entry = sketch_store::sheet_target(s, p, cmd)?;
        let owner = s.drawing(cmd)?;
        let sk = &owner.sheet_sketch(entry.sketch).ok_or_else(|| bad(cmd, "the edited sheet sketch no longer exists"))?.sketch;
        let latest = sk.constraints.last().ok_or_else(|| bad(cmd, "the sheet dimension was not stored"))?;
        let value = solidcraft_sketch::measure_dimension(sk, &latest.kind).ok_or_else(|| bad(cmd, "could not measure the sheet dimension"))?;
        measured(latest.kind.is_angle(), value)
    } else {
        let (angle, unit) = solved_measure(s, p, cmd, &new_id).unwrap_or(current);
        // Angle measurements wrap clockwise turns into the range 0 to 360 degrees.
        if taper && angle > 180.0 { (round6(angle - 360.0), unit) } else { (angle, unit) }
    };
    if driven {
        return Ok(DimensionResult {
            constraint: None,
            param: (!param.is_empty()).then_some(param),
            driven: Some(true),
            kind: kind_name.to_string(),
            expression: None,
            measured: current.0,
            unit: current.1.to_string(),
            sketch: info,
            scaled: None,
            axis: axis.map(str::to_string),
            defined: None,
            redundant: None,
            determined_by: None,
            created: None,
            param_warnings: Vec::new(),
        });
    }
    if on_sheet {
        return Ok(DimensionResult {
            param: None,
            driven: Some(false),
            kind: kind_name.to_string(),
            expression: Some(param),
            measured: current.0,
            unit: current.1.to_string(),
            sketch: info,
            scaled: None,
            axis: axis.map(str::to_string),
            defined: None,
            redundant: None,
            determined_by: None,
            created: None,
            param_warnings: Vec::new(),
            constraint: None,
        });
    }
    // A dimension must not reference a driven dimension of this sketch or a later sketch (#14426).
    if let Err(err) = s.doc.check_driven_timeline() {
        s.doc = start;
        s.refresh();
        return Err(bad(cmd, format!("value: {err}")));
    }
    // A dimension the sketch already determines cannot drive it: it is refused, or with
    // `if_redundant: "driven"` placed as a driven (reference) dimension instead.
    let by = redundancy(s, p, cmd, before, &info, residual, &new_id)
        .map_err(|_| bad(cmd, "that dimension conflicts with the sketch: other constraints already determine it with a different value"))?;
    if let Some(by) = by {
        if str_(p, "if_redundant").is_some_and(|m| m.eq_ignore_ascii_case("driven")) {
            s.doc = start;
            let mut q = p.clone();
            q["driven"] = json!(true);
            if let Some(o) = q.as_object_mut() {
                o.remove("if_redundant");
                o.remove("value");
            }
            // As in `entities`, a model edge is by now the curve it projects to.
            if !far_ids.is_empty() {
                q["far"] = json!(far_ids);
            }
            let mut out = dimension_result(s, &q)?;
            out.redundant = Some(true);
            out.determined_by = Some(by);
            return Ok(out);
        }
        return Err(bad(
            cmd,
            format!("that dimension is already determined by {}; add it as a driven (reference) dimension with driven: true", listed(&by)),
        ));
    }
    let v = s.doc.param(&param).map(|p| p.expr.clone()).unwrap_or_default();
    Ok(DimensionResult {
        constraint: None,
        param: Some(param),
        driven: None,
        kind: kind_name.to_string(),
        expression: Some(v),
        measured: current.0,
        unit: current.1.to_string(),
        sketch: info,
        scaled: scaled.map(round6),
        axis: axis.map(str::to_string),
        defined: defines.map(|(name, _)| name),
        redundant: None,
        determined_by: None,
        created: None,
        param_warnings: Vec::new(),
    })
}

/// A dimension's measured value as reported, in the unit its expression is written in.
fn measured(is_angle: bool, v: f64) -> (f64, &'static str) {
    if is_angle { (round6(v.to_degrees()), "deg") } else { (round6(v), "mm") }
}

/// Whether the sketch's constraints already fix line `l`'s direction: a Horizontal, Vertical or
/// angle on it (or Horizontal/Vertical on its two ends), or a Parallel, Collinear, Perpendicular
/// or Angle to a line whose direction is fixed or which is linked (an axis, a projected edge).
/// A relation to free lines only makes them turn together, so it does not count.
fn direction_fixed(sk: &Sketch, l: usize) -> bool {
    let absolute = |x: usize| {
        let ends = match sk.curves.get(x).map(|c| &c.kind) {
            Some(CurveKind::Line { a, b }) => Some((*a, *b)),
            _ => None,
        };
        sk.constraints.iter().filter(|c| !c.driven).any(|c| match c.kind {
            ConstraintKind::HorizontalPoints { p, q } | ConstraintKind::VerticalPoints { p, q } => {
                ends.is_some_and(|(a, b)| (p == a && q == b) || (p == b && q == a))
            }
            ConstraintKind::Horizontal { l: y } | ConstraintKind::Vertical { l: y } | ConstraintKind::LineAngle { l: y, .. } => y == x,
            _ => false,
        })
    };
    let linked = |x: usize| sk.curves.get(x).is_some_and(|c| c.link.is_some());
    let mut seen = vec![l];
    let mut next = vec![l];
    while let Some(x) = next.pop() {
        if absolute(x) || (x != l && linked(x)) {
            return true;
        }
        for c in sk.constraints.iter().filter(|c| !c.driven) {
            let other = match c.kind {
                ConstraintKind::Parallel { a, b }
                | ConstraintKind::Collinear { a, b }
                | ConstraintKind::Perpendicular { a, b }
                | ConstraintKind::Angle { a, b, .. } => {
                    if a == x {
                        Some(b)
                    } else if b == x {
                        Some(a)
                    } else {
                        None
                    }
                }
                _ => None,
            };
            if let Some(o) = other
                && !seen.contains(&o)
            {
                seen.push(o);
                next.push(o);
            }
        }
    }
    false
}

/// What the dimension just added (the sketch's last constraint) measures on the solved sketch.
/// The dimension is found by its id: a Parallel added after it is not it.
fn solved_measure(s: &Session, p: &Value, cmd: &str, id: &str) -> Option<(f64, &'static str)> {
    let sk = sketch_store::read(&s.doc, sketch_store::target(s, p, cmd).ok()?).ok()?;
    let k = &sk.constraints.iter().find(|c| c.id == id)?.kind;
    Some(measured(k.is_angle(), solidcraft_sketch::measure_dimension(sk, k)?))
}

/// The type of a dimension between `a` and `b` (two points or a line's ends). `auto` takes it
/// from where the text is placed ([`solidcraft_sketch::linear_axis`], the rule a drawing's
/// Dimension tool shares); with no text it stays the distance between them; other types are
/// returned unchanged.
fn auto_orientation(ty: &str, a: Vec2, b: Vec2, text_at: Option<Vec2>) -> &str {
    let Some(t) = text_at.filter(|_| ty == "auto") else { return ty };
    match solidcraft_sketch::linear_axis(a, b, t) {
        solidcraft_sketch::LinearAxis::Aligned => ty,
        solidcraft_sketch::LinearAxis::Horizontal => "horizontal",
        solidcraft_sketch::LinearAxis::Vertical => "vertical",
    }
}

/// Midpoint pairs choose an axis as soon as the text passes their bounding box: above or below
/// it the horizontal distance, beside it the vertical one. Inside it and in its outer corners
/// they keep the distance between them, as before #7355. Keeping the aligned sector inside that
/// box avoids requiring a long pointer move for shallow diagonals; explicit types and already
/// aligned points retain their behavior.
fn midpoint_orientation(ty: &str, a: Vec2, b: Vec2, text_at: Option<Vec2>) -> &str {
    let Some(t) = text_at.filter(|_| ty == "auto") else { return ty };
    let d = b - a;
    let len = d.len();
    if !t.x.is_finite() || !t.y.is_finite() || d.x.abs() <= 1e-9 * len || d.y.abs() <= 1e-9 * len {
        return ty;
    }
    let between = |v: f64, p: f64, q: f64| p.min(q) <= v && v <= p.max(q);
    match (between(t.x, a.x, b.x), between(t.y, a.y, b.y)) {
        (true, false) => "horizontal",
        (false, true) => "vertical",
        _ => ty,
    }
}

/// Inside this band around the boundary between the two half-axes (the ratio of how far the
/// text is pulled across the major axis to how far past its end, both scaled by the half-axes),
/// a dimension being placed keeps the half-axis it had, so the preview does not flip back and
/// forth while the pointer crosses slowly.
const HALF_AXIS_DEAD_ZONE: f64 = 1.25;

/// Whether a driving dimension already holds ellipse `e`'s major and its minor half-axis: a
/// half-axis to an axis end (or the minor radius), or the whole axis, along its line or between
/// its ends.
fn half_axes_held(sk: &Sketch, e: usize, c: usize, m: usize, major: Option<(usize, usize)>, minor: Option<(usize, usize, usize)>) -> (bool, bool) {
    let pair = |p: usize, q: usize, a: usize, b: usize| (p == a && q == b) || (p == b && q == a);
    let mut held = (false, false);
    for k in sk.constraints.iter().filter(|k| !k.driven) {
        match k.kind {
            ConstraintKind::Distance { p, q, .. } => {
                let minor_end = |x: usize| minor.is_some_and(|(_, n1, n2)| x == n1 || x == n2);
                if pair(p, q, c, m) || major.is_some_and(|(_, m2)| pair(p, q, c, m2) || pair(p, q, m, m2)) {
                    held.0 = true;
                } else if minor.is_some_and(|(_, n1, n2)| pair(p, q, n1, n2)) || (p == c && minor_end(q)) || (q == c && minor_end(p)) {
                    held.1 = true;
                }
            }
            ConstraintKind::Length { l, .. } => {
                held.0 |= major.is_some_and(|(line, _)| line == l);
                held.1 |= minor.is_some_and(|(line, ..)| line == l);
            }
            ConstraintKind::Radius { c: on, .. } => held.1 |= on == e,
            // A horizontal (vertical) distance across an axis holds its length when the axis
            // lies that way, the distance then being the length; across a slanted axis it is only
            // a projection.
            ConstraintKind::DistanceX { p, q, value } | ConstraintKind::DistanceY { p, q, value } => {
                let length = sk.point(p).zip(sk.point(q)).map(|(a, b)| a.dist(b));
                if !length.is_some_and(|l| (value.abs() - l).abs() <= 1e-9 * l.max(1.0)) {
                    continue;
                }
                if pair(p, q, c, m) || major.is_some_and(|(_, m2)| pair(p, q, c, m2) || pair(p, q, m, m2)) {
                    held.0 = true;
                } else if minor.is_some_and(|(_, n1, n2)| pair(p, q, n1, n2) || pair(p, q, c, n1) || pair(p, q, c, n2)) {
                    held.1 = true;
                }
            }
            _ => {}
        }
    }
    held
}

/// Which half-axis of an ellipse a dimension measures, and the axis end it goes to. `ends` is
/// what it has of its axes: the major end (always its own), the point opposite it, the minor
/// axis's ends. The choice does not depend on them; the major half-axis goes to the major end
/// when the point opposite is missing, and the minor one has no end (the minor radius) when its
/// axis line is.
/// With `auto` and `text_at` it follows the rule for a line, in the ellipse's own frame: text
/// pulled across the major axis measures along it (the major half-axis), text pulled out past
/// an end of the major axis measures across it (the minor one). The end is the one on the
/// text's side. Without `text_at` it is the minor half-axis, as it always was.
fn ellipse_half_axis(
    sk: &Sketch,
    c: usize,
    ends: (usize, Option<usize>, Option<[usize; 2]>),
    minor: f64,
    ty: &str,
    text_at: Option<Vec2>,
    previous: Option<&str>,
) -> (&'static str, Option<usize>) {
    let (m, m2, minor_ends) = ends;
    let (pc, pm) = (sk.point(c).unwrap_or_default(), sk.point(m).unwrap_or_default());
    let d = pm - pc;
    let major = d.len();
    let rel = text_at.map(|t| t - pc);
    let along = rel.map(|v| v.dot(d) / (major * major)).filter(|v| v.is_finite()).unwrap_or(0.0);
    let across = rel.map(|v| d.cross(v) / (major * minor)).filter(|v| v.is_finite()).unwrap_or(0.0);
    let which = match ty {
        "major" => "major",
        "minor" => "minor",
        _ => {
            let (x, y) = (along.abs(), across.abs());
            match previous {
                Some(keep @ ("major" | "minor")) if y < x * HALF_AXIS_DEAD_ZONE && x < y * HALF_AXIS_DEAD_ZONE => {
                    if keep == "major" {
                        "major"
                    } else {
                        "minor"
                    }
                }
                _ if y > x => "major",
                _ => "minor",
            }
        }
    };
    if which == "major" {
        (which, Some(if along < 0.0 { m2.unwrap_or(m) } else { m }))
    } else {
        let end = minor_ends.map(|[n1, n2]| {
            let side = sk.point(n1).map(|q| d.cross(q - pc)).unwrap_or(1.0);
            if across * side < 0.0 { n2 } else { n1 }
        });
        (which, end)
    }
}

/// Keep a dimension's text where it was placed (`at`, sketch coordinates), relative to the
/// dimension so it follows the geometry. `offset`, the place already in that relative form,
/// is kept as given instead: it is where the text goes whatever the command did to the sketch
/// before storing it (a first dimension that scales the sketch), as the Dimension tool's
/// automatic placement sends it (#29994).
fn place_text(sk: &mut Sketch, id: &str, at: Option<Vec2>, offset: Option<Vec2>) {
    let Some(i) = sk.constraints.iter().position(|c| c.id == id) else { return };
    let text = match (at, offset, sk.constraints.get(i).and_then(|c| solidcraft_sketch::dim_frame(sk, &c.kind))) {
        (_, Some(offset), Some(_)) => Some(offset),
        (Some(at), None, Some(f)) => Some(solidcraft_sketch::encode_text(&f, at)),
        _ => None,
    };
    if let Some(c) = sk.constraints.get_mut(i) {
        c.text = text.filter(|t| t.is_finite() && t.x.abs() < 1e9 && t.y.abs() < 1e9);
    }
}

fn dimension_text(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.dimension_text";
    let key = str_(p, "dimension").ok_or_else(|| bad(cmd, "`dimension` must be a dimension id or parameter name"))?.to_string();
    let at = if bool_(p, "reset").unwrap_or(false) { None } else { Some(req_vec2(cmd, p, "at")?) };
    let (id, info) = edit_solve(s, p, cmd, false, |sk, _| {
        if sk.wire_constraints.iter().any(|c| c.kind.is_dimension() && (c.id == key || c.param.as_deref() == Some(key.as_str()))) {
            return Err(bad(cmd, format!("`{key}` is a 3D dimension: 3D dimensions have no text to move yet (#10617)")));
        }
        let c = sk
            .constraints
            .iter()
            .find(|c| c.kind.is_dimension() && (c.id == key || c.param.as_deref() == Some(key.as_str())))
            .ok_or_else(|| bad(cmd, format!("no dimension `{key}` in this sketch")))?;
        let id = c.id.clone();
        place_text(sk, &id, at, None);
        Ok(id)
    })?;
    reply(cmd, DimensionTextResult { dimension: id, sketch: info, param_warnings: Vec::new() })
}

/// Dimension a point (or a parallel line) to line `l` as a diameter: when `l` is a centerline
/// (unless a plain distance was asked for) or when a diameter was asked for.
fn diameter_about(sk: &Sketch, l: usize, ty: &str) -> bool {
    ty == "diameter" || (ty == "auto" && sk.curves.get(l).is_some_and(|c| c.centerline))
}

fn arc_len(sk: &Sketch, c: usize) -> Option<f64> {
    match sk.segs(c).first()? {
        cad_values::Seg2::Arc { radius, sweep, .. } if matches!(sk.curves.get(c)?.kind, CurveKind::Arc { .. }) => Some(radius * sweep),
        _ => None,
    }
}

/// Whether two arcs are the two caps of a straight slot: each shares its end points with the same
/// two lines (the slot's sides), and those sides are tangent to both caps. The distance between
/// the caps is then their centre-to-centre distance, not the gap between their inner edges (#7464).
fn slot_caps(sk: &Sketch, a: usize, b: usize) -> bool {
    if a == b {
        return false;
    }
    let arc = |c: usize| match sk.curves.get(c).map(|x| &x.kind) {
        Some(CurveKind::Arc { c, a, b }) => sk.point(*c).map(|centre| (centre, *a, *b)),
        _ => None,
    };
    let (Some((ca, a0, a1)), Some((cb, b0, b1))) = (arc(a), arc(b)) else {
        return false;
    };
    // Count the sides that run between the two caps and are tangent to both. Tangency keeps two
    // arcs joined by two lines but bulging inward out of it: for those, centre distance plus both
    // radii is not the overall length.
    let mut sides = 0;
    for c in &sk.curves {
        let CurveKind::Line { a: la, b: lb } = &c.kind else {
            continue;
        };
        let on = |p: &usize, (x, y): (usize, usize)| *p == x || *p == y;
        let (pa, pb) = if on(la, (a0, a1)) && on(lb, (b0, b1)) {
            (*la, *lb)
        } else if on(lb, (a0, a1)) && on(la, (b0, b1)) {
            (*lb, *la)
        } else {
            continue;
        };
        if tangent_at(sk, pa, pb, ca) && tangent_at(sk, pb, pa, cb) {
            sides += 1;
        }
    }
    sides >= 2
}

/// Whether the line from `p` to `q` is tangent to the circle about `centre` at `p`: its direction
/// is perpendicular to the radius from `centre` to `p`.
fn tangent_at(sk: &Sketch, p: usize, q: usize, centre: Vec2) -> bool {
    let (Some(p), Some(q)) = (sk.point(p), sk.point(q)) else {
        return false;
    };
    match ((q - p).normalized(), (p - centre).normalized()) {
        (Some(d), Some(r)) => d.dot(r).abs() < 1e-9,
        _ => false,
    }
}

/// The angle dimension between two lines whose sector contains `t` (the text position): returns
/// the constraint and the current value of that sector angle.
fn angle_by_sector(a: usize, b: usize, (a0, a1): (Vec2, Vec2), (b0, b1): (Vec2, Vec2), t: Vec2) -> Option<(ConstraintKind, f64)> {
    let (da, db) = ((a1 - a0).normalized()?, (b1 - b0).normalized()?);
    let den = da.cross(db);
    if den.abs() < 1e-12 {
        return None;
    }
    let s = (b0 - a0).cross(db) / den;
    let x = a0 + da * s;
    let ta = (t - x).angle();
    // The four rays from the intersection, with their line and direction sign.
    let mut rays: Vec<(f64, usize, bool)> = vec![(da.angle(), a, true), ((-da).angle(), a, false), (db.angle(), b, true), ((-db).angle(), b, false)];
    rays.sort_by(|p, q| p.0.total_cmp(&q.0));
    let tau = std::f64::consts::TAU;
    for k in 0..4 {
        let (s0, l0, p0) = rays[k];
        let (s1, l1, p1) = rays[(k + 1) % 4];
        let span = (s1 - s0).rem_euclid(tau);
        let off = (ta - s0).rem_euclid(tau);
        if off <= span && l0 != l1 {
            return Some((ConstraintKind::Angle { a: l0, b: l1, value: span, flip: p0 != p1 }, span));
        }
    }
    None
}

/// The angle dimension between two lines that run from one shared end, measured from that end
/// towards their other ends (#2724), and its supplement; None when they share no end or are
/// collinear.
fn angle_from_shared_end(
    a: usize,
    b: usize,
    (a0, a1): (Vec2, Vec2),
    (b0, b1): (Vec2, Vec2),
) -> Option<((ConstraintKind, f64), (ConstraintKind, f64))> {
    let tol = 1e-9 * a0.dist(a1).max(b0.dist(b1)).max(1.0);
    // The sign that turns each line's direction into its ray away from the shared end.
    let (sa, sb) = [(a0, b0, 1.0, 1.0), (a0, b1, 1.0, -1.0), (a1, b0, -1.0, 1.0), (a1, b1, -1.0, -1.0)]
        .into_iter()
        .find(|(p, q, ..)| p.dist(*q) <= tol)
        .map(|(_, _, sa, sb)| (sa, sb))?;
    let (ra, rb) = ((a1 - a0) * sa, (b1 - b0) * sb);
    let mut ang = ra.cross(rb).det_atan2(ra.dot(rb));
    let (mut first, mut second) = ((a, sa), (b, sb));
    if ang < 0.0 {
        ang = -ang;
        std::mem::swap(&mut first, &mut second);
    }
    if !(ang > 1e-9 && ang < std::f64::consts::PI - 1e-9) {
        return None;
    }
    // The constraint turns the first line's direction onto the second's, negated when the
    // two rays run against their lines' directions differently.
    let flip = first.1 * second.1 < 0.0;
    let between = (ConstraintKind::Angle { a: first.0, b: second.0, value: ang, flip }, ang);
    let supplement = (ConstraintKind::Angle { a: second.0, b: first.0, value: std::f64::consts::PI - ang, flip: !flip }, std::f64::consts::PI - ang);
    Some((between, supplement))
}

pub(super) fn round6(x: f64) -> f64 {
    (x * 1e6).round() / 1e6
}

fn line_ends(sk: &Sketch, l: usize) -> (usize, usize) {
    match sk.curves.get(l).map(|c| &c.kind) {
        Some(CurveKind::Line { a, b }) => (*a, *b),
        _ => (0, 0),
    }
}

// ---------------------------------------------------------------------------------------------
// Editing

fn construction(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.construction";
    let ids = if p.get("curves").is_some_and(|v| !v.is_null()) { string_list(cmd, p, "curves")? } else { Vec::new() };
    let point_ids = if p.get("points").is_some_and(|v| !v.is_null()) { string_list(cmd, p, "points")? } else { Vec::new() };
    if ids.is_empty() && point_ids.is_empty() {
        return Err(bad(cmd, CONSTRUCTION_IDS_FORM));
    }
    let want = bool_(p, "value");
    let (n, info) = edit_solve(s, p, cmd, false, |sk, _| {
        let cs: Vec<usize> =
            ids.iter().map(|id| sk.curve_index(id).ok_or_else(|| bad(cmd, format!("unknown curve `{id}`")))).collect::<Result<_>>()?;
        let ps: Vec<usize> =
            point_ids.iter().map(|id| sk.point_index(id).ok_or_else(|| bad(cmd, format!("unknown point `{id}`")))).collect::<Result<_>>()?;
        // The selection switches together (a slot or polygon as a whole): to construction
        // unless all of it already is (the origin never counts: it stays as it is). Projected curves may switch too. A centerline that
        // becomes construction stops being a centerline (one line type at a time).
        let all_construction = cs.iter().all(|c| sk.curves.get(*c).is_some_and(|c| c.construction))
            && ps.iter().all(|q| *q == 0 || sk.points.get(*q).is_some_and(|q| q.construction));
        let to = want.unwrap_or(!all_construction);
        if !to && cs.iter().any(|&curve| sk.is_control_polygon_segment(curve)) {
            return Err(bad(cmd, "control polygon segments stay construction lines"));
        }
        let mut n = 0;
        for c in cs {
            if let Some(cu) = sk.curves.get_mut(c)
                && (cu.construction != to || to && cu.centerline || !to && cu.infinite)
            {
                cu.construction = to;
                if to {
                    cu.centerline = false;
                } else {
                    // A normal line is a finite one.
                    cu.infinite = false;
                }
                n += 1;
            }
        }
        for q in ps {
            // The origin is the sketch's own reference: it is never a hole site, and stays as it is.
            if q != 0
                && let Some(pt) = sk.points.get_mut(q)
                && pt.construction != to
            {
                pt.construction = to;
                n += 1;
            }
        }
        Ok((n, to))
    })?;
    reply(cmd, ConstructionResult { changed: n.0, construction: n.1, sketch: info, param_warnings: Vec::new() })
}

/// The outer curves and holes of the letters "every profile" takes from `sketch`, when a letter
/// there has a hole of its own and every profile is the default pick; otherwise none. Read before a
/// text is broken off, for [`keep_letter_holes`].
fn letter_loops(s: &Session, sketch: u64) -> Vec<(Vec<String>, Vec<Vec<String>>)> {
    let st = s.model.state();
    let Some(ss) = st.sketch(sketch) else { return Vec::new() };
    let counters = solidcraft_sketch::text_counters(&ss.sketch, &ss.profiles);
    if !counters.contains(&true) || solidcraft_doc::default_profile_selection(ss) != ProfileSel::All {
        return Vec::new();
    }
    ss.profiles.iter().zip(counters).filter(|(_, counter)| !counter).map(|(p, _)| (p.outer_curves.clone(), p.hole_curves.clone())).collect()
}

/// A text of `sketch` becomes plain curves. "Every profile" leaves a letter's hole open only while
/// the letter is a text, so a feature that takes every profile would fill the hole of an O. It
/// takes the default pick instead, which leaves a loop inside another open whatever drew it; a
/// feature that cannot hold that one takes the letters still whole, by their curves.
fn keep_letter_holes(doc: &mut solidcraft_doc::Document, sk: &Sketch, sketch: u64, letters: &[(Vec<String>, Vec<Vec<String>>)], cmd: &str) {
    let whole: Vec<(Vec<String>, Vec<Vec<String>>)> =
        letters.iter().filter(|(outer, _)| outer.iter().all(|id| sk.curve_index(id).is_some())).cloned().collect();
    if letters.is_empty() {
        return;
    }
    let with = |kind: &FeatureKind, new: &ProfileSel| {
        let mut kind = kind.clone();
        let mut changed = false;
        for (_, sel) in kind.profile_sels_mut().into_iter().filter(|(of, sel)| *of == sketch && **sel == ProfileSel::All) {
            *sel = new.clone();
            changed = true;
        }
        changed.then_some(kind)
    };
    for f in &mut doc.features {
        let Some(kind) = with(&f.kind, &ProfileSel::DrawnMaterial) else { continue };
        if super::features::check_drawn_material(&kind, cmd).is_ok() {
            f.kind = kind;
        } else if !whole.is_empty() {
            let loops: Vec<Vec<String>> = whole.iter().map(|(outer, _)| outer.clone()).collect();
            let holes: Vec<Vec<Vec<String>>> = whole.iter().map(|(_, holes)| holes.clone()).collect();
            if let Some(kind) = with(&f.kind, &ProfileSel::Curves { loops, sides: Vec::new(), holes, beside: Vec::new() }) {
                f.kind = kind;
            }
        }
    }
}

pub(super) fn sketch_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.delete";
    let ids = string_list(cmd, p, "entities")?;
    if ids.is_empty() {
        return Err(bad(cmd, "`entities` must list sketch entity ids"));
    }
    let model_edit = !s.sheet_sketching();
    if model_edit
        && let Ok(id) = sketch_store::target(s, p, cmd)
        && let Ok(sk) = sketch_store::read(&s.doc, id)
        && ids.iter().all(|wire| sk.wire_index(wire).and_then(|i| sk.wires.get(i)).is_some_and(|w| w.ink_diameter.is_some()))
    {
        super::sketch_3d::ink::delete_strokes(s, id, &ids)?;
        return reply(
            cmd,
            DeleteResult { deleted: ids.len(), sketch: None, broken_links: Vec::new(), released_patterns: Vec::new(), param_warnings: Vec::new() },
        );
    }
    // The last piece cut from a projected edge takes the edge's hidden source with it (#8979),
    // and the link stays for its other edges, as when Trim takes a whole projected edge.
    let mut ids = ids;
    let mut sources_gone = false;
    if let Ok(target) = sketch_store::target(s, p, cmd)
        && let Ok(sk) = sketch_store::read(&s.doc, target)
    {
        let cut = sk.cut_sources();
        let sources: Vec<String> = sk
            .curves
            .iter()
            .enumerate()
            .filter(|(i, c)| cut.get(*i).copied().unwrap_or(false) && !ids.contains(&c.id))
            .filter(|(_, c)| sk.curves.iter().filter(|q| q.cut_from.as_deref() == Some(c.id.as_str())).all(|q| ids.contains(&q.id)))
            .map(|(_, c)| c.id.clone())
            .collect();
        sources_gone = !sources.is_empty();
        ids.extend(sources);
    }
    // Explicit preservation records removed source edges; the default breaks the remaining link.
    let preserve = match p.get("preserve_projection_link") {
        None => sources_gone,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err(bad(cmd, "`preserve_projection_link` must be a boolean")),
    };
    let pieces = if preserve {
        sketch_store::target(s, p, cmd)
            .ok()
            .and_then(|id| Some((id, sketch_store::read(&s.doc, id).ok()?)))
            .map(|(id, sk)| super::sketch_project::link_pieces(s, &s.doc, id, &super::sketch_links::touched_links(sk, &ids)))
            .unwrap_or_default()
    } else {
        Default::default()
    };
    let letters = if model_edit { sketch_store::target(s, p, cmd).ok().map(|id| (id, letter_loops(s, id))) } else { None };
    let mut patterns = Vec::new();
    let live_driven = measured_now(s);
    let ((n, broken), info) = edit_solve(s, p, cmd, false, |sk, doc| {
        patterns.clone_from(&sk.patterns);
        let mut curves = Vec::new();
        let mut points = Vec::new();
        let mut cons = Vec::new();
        let mut removed_patterns: Vec<String> = Vec::new();
        let mut copy_points = Vec::new();
        // 3D constraints and curves (#10608) go after the loop, so a curve and its own
        // constraint can be deleted together.
        let (mut wire_cons, mut wires) = (Vec::new(), Vec::new());
        // Every member of the open group named: it is closed first, so the curves drawn in it go
        // with it.
        let mut ids = ids.clone();
        if let Some(open) = sk.open_group_now().filter(|b| !b.curves.is_empty() && b.curves.iter().all(|c| ids.contains(c))).map(|b| b.id.clone()) {
            let closed = sk.close_group(&open).map_err(|e| bad(cmd, e.to_string()))?;
            ids.extend(closed.added);
        }
        for id in &ids {
            if let Some(c) = sk.curve_index(id) {
                curves.push(c);
            } else if let Some(q) = sk.point_index(id) {
                if q == 0 {
                    return Err(bad(cmd, "the sketch origin cannot be deleted"));
                }
                points.push(q);
            } else if sk.constraints.iter().any(|c| &c.id == id) {
                cons.push(id.clone());
            } else if sk.wire_constraints.iter().any(|c| &c.id == id) {
                wire_cons.push(id.clone());
            } else if sk.wire_index(id).is_some() {
                wires.push(id.clone());
            } else if sk.link(id).is_some() {
                curves.extend(sk.link_curves(id));
                points.extend(sk.link_points(id));
            } else if sk.groups.iter().any(|b| &b.id == id) {
                // A group's id ungroups it: its curves stay, as plain geometry.
                sk.ungroup(id)?;
            } else if let Some(pattern) = sk.patterns.iter().find(|pattern| &pattern.id == id) {
                // A pattern goes with its copies and their relations; its sources stay (#12081).
                removed_patterns.push(id.clone());
                for instance in &pattern.instances {
                    curves.extend(instance.curves.iter().filter_map(|c| sk.curve_index(c)));
                    copy_points.extend(instance.points.iter().filter_map(|(_, q)| sk.point_index(q)));
                    cons.extend(instance.constraints.iter().cloned());
                }
                // Its spacing dimension names the pattern, not a copy.
                let spacing = sk.constraints.iter().filter(|c| matches!(&c.kind, ConstraintKind::PatternSpacing { pattern, .. } if pattern == id));
                cons.extend(spacing.map(|c| c.id.clone()));
            } else {
                return Err(bad(cmd, format!("unknown sketch entity `{id}`")));
            }
        }
        // A copy's point that a curve which stays is drawn from stays with it: removing the point
        // would take that curve along.
        let kept_points: std::collections::BTreeSet<usize> =
            sk.curves.iter().enumerate().filter(|(i, _)| !curves.contains(i)).flat_map(|(_, c)| c.kind.point_ids()).collect();
        points.extend(copy_points.into_iter().filter(|q| !kept_points.contains(q)));
        super::sketch_group::refuse_open_axis(sk, &curves, &points, cmd)?;
        // A group whose axis goes is ungrouped first, while its axis still gives its size.
        let ungrouping: Vec<String> = sk
            .groups
            .iter()
            .filter(|b| {
                sk.curve_index(&b.axis)
                    .is_some_and(|a| curves.contains(&a) || sk.curves.get(a).is_some_and(|c| c.kind.point_ids().iter().any(|q| points.contains(q))))
            })
            .map(|b| b.id.clone())
            .collect();
        for b in &ungrouping {
            sk.ungroup(b)?;
        }
        sk.remove_wire_constraints(&wire_cons);
        sk.remove_wires(&wires);
        let selected_curves = curves.iter().copied().collect::<std::collections::BTreeSet<_>>();
        let selected_points = points.iter().copied().collect::<std::collections::BTreeSet<_>>();
        let removed = sk
            .curves
            .iter()
            .enumerate()
            .filter(|(index, curve)| selected_curves.contains(index) || curve.kind.point_ids().iter().any(|point| selected_points.contains(point)))
            .map(|(_, curve)| curve.id.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        for offset in &sk.offsets {
            let Some(topology) = &offset.topology else { continue };
            if offset.outputs.iter().any(|id| removed.contains(id.as_str()))
                && topology
                    .roles
                    .iter()
                    .any(|role| !role.retired && role.kind == solidcraft_sketch::OffsetRoleKind::Arc && !removed.contains(role.output.as_str()))
            {
                return Err(bad(cmd, "break the offset association before deleting only part of its curved boundary"));
            }
        }
        // An offset follows its source curves: deleting one releases the offset, and its curves
        // stay as ordinary geometry, as when one of its own curves is deleted.
        let gone = removed.iter().map(|id| id.to_string()).collect::<std::collections::BTreeSet<_>>();
        sk.release_offsets_following(&gone);
        if sk.constraints.iter().any(|c| cons.contains(&c.id) && matches!(c.kind, ConstraintKind::OffsetDistance { .. })) {
            // The solve takes away the corner arcs an offset has no room for any more, and can
            // drop points of a spline's offset, which renumbers those after them: what to delete
            // is found again by its id.
            let named: Vec<String> = curves.iter().filter_map(|c| sk.curves.get(*c).map(|c| c.id.clone())).collect();
            let named_points: Vec<String> = points.iter().filter_map(|q| sk.points.get(*q).map(|q| q.id.clone())).collect();
            let report = solve_current(sk, doc, live_driven.as_ref())?;
            if !report.keeps_orientation() {
                return Err(bad(cmd, unsolved(&report, "cannot remove an offset dimension from a conflicting sketch")));
            }
            sk.refresh_offsets()?;
            curves = named.iter().filter_map(|id| sk.curve_index(id)).collect();
            points = named_points.iter().filter_map(|id| sk.point_index(id)).collect();
        }
        sk.constraints.retain(|c| !cons.contains(&c.id));
        sk.patterns.retain(|pattern| !removed_patterns.contains(&pattern.id));
        let (kept, mut broken) =
            if preserve { super::sketch_links::omit_removed(sk, &pieces, &curves, &points, cmd)? } else { (Default::default(), Vec::new()) };
        // The source edge's name of each curve of a link that stays, by curve id, while its names
        // stand one for one for its curves: the curves going take theirs with them (below).
        let edge_names: Vec<(String, std::collections::BTreeMap<String, String>)> = sk
            .links
            .iter()
            .filter(|l| kept.contains(&l.id))
            .filter_map(|l| {
                let held = sk.link_curves(&l.id);
                (!held.is_empty() && held.len() == l.curve_edges.len()).then(|| {
                    let names = held.iter().zip(&l.curve_edges).filter_map(|(c, name)| Some((sk.curves.get(*c)?.id.clone(), name.clone()))).collect();
                    (l.id.clone(), names)
                })
            })
            .collect();
        let pids: Vec<String> = points.iter().filter_map(|q| sk.points.get(*q).map(|x| x.id.clone())).collect();
        // Linked geometry (from the model, or a text's outlines), by its entity count before the
        // delete (#5098).
        let size = |sk: &Sketch, id: &str| sk.link_curves(id).len() + sk.link_points(id).len();
        let linked: Vec<(String, usize)> = sk.links.iter().map(|l| (l.id.clone(), size(sk, &l.id))).collect();
        // A 3D constraint held to a 2D curve or point goes with it: left behind, it would name
        // nothing and the sketch would not evaluate.
        let flat = |sk: &Sketch| {
            sk.curves.iter().map(|c| c.id.clone()).chain(sk.points.iter().map(|q| q.id.clone())).collect::<std::collections::BTreeSet<_>>()
        };
        let held_2d = if sk.wire_constraints.is_empty() { Default::default() } else { flat(sk) };
        sk.remove_curves(&curves);
        let pidx: Vec<usize> = pids.iter().filter_map(|id| sk.point_index(id)).collect();
        sk.remove_points(&pidx);
        if !held_2d.is_empty() {
            for id in held_2d.difference(&flat(sk)) {
                sk.drop_wire_constraints_on(id);
            }
        }
        // The link's names stay one for one with the curves it keeps, in their order: a later
        // delete finds its curves by them, and an update matches the fresh edges to them
        // (`update_link_named_pieces`). A curve without a recorded name leaves none.
        for (id, names) in &edge_names {
            let rest: Option<Vec<String>> =
                sk.link_curves(id).iter().map(|c| sk.curves.get(*c).and_then(|curve| names.get(&curve.id).cloned())).collect();
            if let Some(link) = sk.links.iter_mut().find(|l| l.id == *id) {
                link.curve_edges = rest.unwrap_or_default();
            }
        }
        // Part of a link deleted that its source cannot leave out (its edges, or a text's words):
        // the rest is broken off where it is. Still linked, the next refresh would rebuild the
        // whole link, deleted curves and all, as normal geometry.
        for (id, before) in &linked {
            if sk.link(id).is_some() && !kept.contains(id) && size(sk, id) < *before {
                if preserve && sk.link(id).is_some_and(|l| l.kind == solidcraft_sketch::LinkKind::Text) {
                    broken.push((id.clone(), "part of a text cannot be left out of it".to_string()));
                }
                if let Some((sketch, loops)) = &letters
                    && sk.link(id).is_some_and(|l| l.kind == solidcraft_sketch::LinkKind::Text)
                {
                    keep_letter_holes(doc, sk, *sketch, loops, cmd);
                }
                sk.break_link(id)?;
            }
        }
        if model_edit {
            doc.prune_model_params();
        }
        Ok((ids.len(), broken))
    })?;
    if model_edit {
        s.doc_mut().prune_model_params();
    }
    // What remained of these projections is normal geometry now, and why.
    let broken_links = broken.into_iter().map(|(link, why)| BrokenLink { link, why }).collect();
    let released_patterns = super::sketch_modify::released_patterns(s, p, cmd, &patterns)?;
    reply(cmd, DeleteResult { deleted: n, sketch: info, broken_links, released_patterns, param_warnings: Vec::new() })
}

fn reflect_across_line(p: Vec2, a: Vec2, b: Vec2) -> Option<Vec2> {
    let d = b - a;
    let len2 = d.x * d.x + d.y * d.y;
    if len2 < 1e-18 {
        return None;
    }
    let v = p - a;
    let foot = a + d * ((v.x * d.x + v.y * d.y) / len2);
    Some(foot * 2.0 - p)
}

fn find_mirrored_curve(
    sk: &Sketch,
    cur_ci: usize,
    cur_pi: usize,
    other_pi: usize,
    l: usize,
    seen_curves: &std::collections::HashSet<usize>,
) -> Option<usize> {
    let (ax_a, ax_b) = line_pts(sk, l)?;
    let cur = sk.curves.get(cur_ci)?;
    let cur_others: Vec<usize> = cur.kind.point_ids().into_iter().filter(|&x| x != cur_pi).collect();
    let sym_pair = |x: usize, y: usize| {
        x == y
            || sk
                .constraints
                .iter()
                .any(|c| matches!(c.kind, ConstraintKind::Symmetric { p, q, l: axis } if axis == l && ((p == x && q == y) || (p == y && q == x))))
    };
    let offset_curves: std::collections::HashSet<&str> = sk
        .offsets
        .iter()
        .flat_map(|o| o.outputs.iter().map(String::as_str))
        .chain(sk.freeform_offsets.iter().map(|o| o.output.as_str()))
        .chain(sk.freeform_chain_offsets.iter().flat_map(|o| o.outputs.iter().map(String::as_str)))
        .collect();

    sk.curves.iter().enumerate().position(|(mc, cu)| {
        if mc == cur_ci
            || seen_curves.contains(&mc)
            || !cu.kind.uses(other_pi)
            || sk.is_linked_curve(mc)
            || offset_curves.contains(cu.id.as_str())
            || std::mem::discriminant(&cu.kind) != std::mem::discriminant(&cur.kind)
        {
            return false;
        }
        let mc_others: Vec<usize> = cu.kind.point_ids().into_iter().filter(|&x| x != other_pi).collect();
        if mc_others.len() != cur_others.len() {
            return false;
        }
        cur_others.iter().all(|&co| {
            let Some(co_pos) = sk.point(co) else { return false };
            let Some(reflected) = reflect_across_line(co_pos, ax_a, ax_b) else { return false };
            mc_others.iter().any(|&mo| sym_pair(co, mo) || sk.point(mo).is_some_and(|mp| mp.dist(reflected) <= 1e-2))
        })
    })
}

fn seg2_to_record_curve(seg: &cad_values::Seg2) -> Option<(solidcraft_kernel::api::record::brep::Curve, Option<[f64; 2]>)> {
    use cad_values::Seg2;
    use solidcraft_kernel::api::record::brep::{Curve as RecordCurve, Frame};
    match *seg {
        Seg2::Line { a, b } => Some((RecordCurve::Line { start: [a.x, a.y, 0.0], end: [b.x, b.y, 0.0] }, None)),
        Seg2::Arc { center, radius, start, sweep } => {
            if !(radius.is_finite() && radius > 0.0 && start.is_finite() && sweep.is_finite() && sweep.abs() > 1e-12) {
                return None;
            }
            if sweep >= 0.0 {
                let frame = Frame { origin: [center.x, center.y, 0.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
                Some((RecordCurve::Circle { frame, radius }, Some([start, start + sweep])))
            } else {
                let frame = Frame { origin: [center.x, center.y, 0.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, -1.0, 0.0] };
                Some((RecordCurve::Circle { frame, radius }, Some([-start, -(start + sweep)])))
            }
        }
        Seg2::Cubic { p0, p1, p2, p3 } => Some((
            RecordCurve::Spline {
                knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                points: vec![[p0.x, p0.y, 0.0], [p1.x, p1.y, 0.0], [p2.x, p2.y, 0.0], [p3.x, p3.y, 0.0]],
            },
            None,
        )),
        Seg2::Conic { a, apex, b, w } => Some((
            RecordCurve::RationalSpline {
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                homogeneous: vec![[a.x, a.y, 0.0, 1.0], [apex.x * w, apex.y * w, 0.0, w], [b.x, b.y, 0.0, 1.0]],
            },
            None,
        )),
        Seg2::Bezier { n, p } => {
            let deg = usize::from(n);
            let mut knots = vec![0.0; deg + 1];
            knots.extend(std::iter::repeat_n(1.0, deg + 1));
            let points: Vec<[f64; 3]> = p.get(0..=deg)?.iter().map(|q| [q.x, q.y, 0.0]).collect();
            Some((RecordCurve::Spline { knots, points }, None))
        }
    }
}

/// The exact pieces of free-form sketch curve `ci` as kernel curves in the sketch's plane, in
/// order, each with the interval it covers (its own range without one). `None` for a curve with
/// no exact form.
fn exact_record_pieces(sk: &Sketch, ci: usize) -> Option<Vec<(solidcraft_kernel::api::record::brep::Curve, Option<[f64; 2]>)>> {
    match sk.exact_segs(ci) {
        Some(segs) => segs.iter().map(seg2_to_record_curve).collect(),
        None => super::sketch_rational::record(sk, ci).map(|record| vec![(record, None)]),
    }
}

/// The length of free-form sketch curve `ci` along its exact pieces, by the kernel's arc length:
/// never that of the polyline drawn for it. `None` where a piece has no exact form or length.
pub(super) fn exact_curve_length(sk: &Sketch, ci: usize) -> Option<f64> {
    let pieces = exact_record_pieces(sk, ci)?;
    let length = pieces.iter().map(|(curve, interval)| solidcraft_kernel::curves::arc_length(curve, *interval).ok()).sum::<Option<f64>>()?;
    (length.is_finite() && length > 0.0).then_some(length)
}

/// Free-form sketch curve `ci` in space, as its exact pieces in order: what Measure finds its
/// distance to another item on. `None` for a curve with no exact form.
pub(super) fn exact_curve_path(sk: &Sketch, ci: usize, plane: &cad_values::Plane) -> Option<Vec<solidcraft_kernel::PathSeg>> {
    match sk.exact_segs(ci) {
        Some(segs) => Some(segs.iter().map(|seg| solidcraft_kernel::PathSeg::of_sketch(plane, seg)).collect()),
        None => solidcraft_kernel::curve_path(&super::sketch_rational::record_in_space(sk, ci, plane)?, [0.0, 1.0]).ok(),
    }
}

/// Compute the model-space detach offset along the exact curve `ci` starting at endpoint `pi`,
/// capped at half the curve's real arc length via `solidcraft_kernel::curves`.
fn real_curve_detach_offset(sk: &Sketch, ci: usize, pi: usize, target_mm: f64) -> Option<Vec2> {
    let (start, end) = sk.curves.get(ci)?.kind.ends()?;
    if pi != start && pi != end {
        return None;
    }
    let pos = sk.point(pi)?;
    let pieces = exact_record_pieces(sk, ci).unwrap_or_else(|| sk.segs(ci).iter().filter_map(seg2_to_record_curve).collect());
    if pieces.is_empty() {
        return Some(Vec2::new(target_mm, 0.0));
    }
    let mut lengths = Vec::new();
    let mut total = 0.0;
    for (curve, ivl) in &pieces {
        let len = solidcraft_kernel::curves::arc_length(curve, *ivl).ok()?;
        lengths.push(len);
        total += len;
    }
    if !(total.is_finite() && total > 1e-12) {
        return Some(Vec2::new(target_mm, 0.0));
    }
    let first_pt = pieces
        .first()
        .and_then(|(c, ivl)| solidcraft_kernel::curves::point_at_arc_length(c, *ivl, false, 0.0).ok())
        .map(|s| Vec2::new(s.point[0], s.point[1]))?;
    let last_pt = pieces
        .last()
        .and_then(|(c, ivl)| solidcraft_kernel::curves::point_at_arc_length(c, *ivl, true, 0.0).ok())
        .map(|s| Vec2::new(s.point[0], s.point[1]))?;
    let from_end = last_pt.dist(pos) < first_pt.dist(pos);
    let mut remaining = target_mm.min(total * 0.5);
    let order: Vec<usize> = if from_end { (0..pieces.len()).rev().collect() } else { (0..pieces.len()).collect() };
    for (step, &idx) in order.iter().enumerate() {
        let len = lengths.get(idx).copied().unwrap_or(0.0);
        let is_last = step + 1 == order.len();
        if remaining <= len || is_last {
            let (curve, ivl) = pieces.get(idx)?;
            let sample = solidcraft_kernel::curves::point_at_arc_length(curve, *ivl, from_end, remaining.min(len)).ok()?;
            return Some(Vec2::new(sample.point[0] - pos.x, sample.point[1] - pos.y));
        }
        remaining -= len;
    }
    None
}

fn detach_point(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.detach_point";
    let curve_id = str_(p, "curve").ok_or_else(|| bad(cmd, "missing `curve`"))?.to_owned();
    let point_ref_str = str_(p, "point").ok_or_else(|| bad(cmd, "missing `point`"))?.to_owned();
    let explicit_offset = match p.get("offset") {
        None | Some(Value::Null) => None,
        Some(v) => Some(move2(v).ok_or_else(|| bad(cmd, "`offset` must be [dx, dy]"))?),
    };
    let distance = match p.get("distance") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let d = v.as_f64().filter(|x| x.is_finite() && *x >= 0.0).ok_or_else(|| bad(cmd, "`distance` must be a non-negative number"))?;
            Some(d)
        }
    };
    let specific_constraint = p.get("constraint").and_then(Value::as_str).map(str::to_owned);
    let ((point, detached_coincident), info) = edit_solve(s, p, cmd, false, |sk, _| {
        let ci = sk.curve_index(&curve_id).ok_or_else(|| bad(cmd, format!("unknown curve `{curve_id}`")))?;
        let pi = sk.resolve_point(&point_ref_str).ok_or_else(|| bad(cmd, format!("unknown sketch point `{point_ref_str}`")))?;
        if !sk.curves.get(ci).is_some_and(|c| c.kind.uses(pi)) {
            return Err(bad(cmd, format!("curve `{curve_id}` does not use point `{point_ref_str}`")));
        }
        if sk.is_linked_curve(ci) {
            return Err(bad(cmd, "cannot detach a projected or linked curve; break its link first"));
        }
        super::sketch_group::refuse_members(sk, std::slice::from_ref(&curve_id), cmd)?;
        let in_offset = sk.offsets.iter().any(|o| o.outputs.iter().any(|id| id == &curve_id)) || sk.is_freeform_offset_output(&curve_id);
        if in_offset {
            return Err(bad(cmd, "break the offset association before detaching its curve"));
        }
        let offset = explicit_offset.or_else(|| distance.and_then(|d| real_curve_detach_offset(sk, ci, pi, d))).unwrap_or(Vec2::ZERO);
        let users = sk.curves.iter().filter(|c| c.kind.uses(pi)).count();
        let coinc_ids: Vec<String> = sk
            .constraints
            .iter()
            .filter(|c| {
                matches!(c.kind, ConstraintKind::Coincident { p, q } if p == pi || q == pi)
                    && specific_constraint.as_ref().is_none_or(|cid| cid == &c.id)
            })
            .map(|c| c.id.clone())
            .collect();
        let protected = pi == 0 || sk.points.get(pi).is_some_and(|pt| pt.fixed || pt.link.is_some() || pt.exprs.is_some());
        if users > 1 || (protected && users >= 1) {
            let pos = sk.point(pi).ok_or_else(|| bad(cmd, "missing point position"))?;
            let new_pos = pos + offset;
            let new_idx = sk.add_point(new_pos, None)?;
            if let Some(cu) = sk.curves.get_mut(ci) {
                cu.kind.map_points(&|x| if x == pi { new_idx } else { x });
            }
            // Mirror detachment across any active Symmetry constraints so mirrored lines stay
            // mirrored and separate from the shared corner cleanly.
            let mut seen_curves = std::collections::HashSet::from([ci]);
            let mut queue = std::collections::VecDeque::from([(ci, pi, new_idx, new_pos)]);
            while let Some((cur_ci, cur_pi, cur_new_idx, cur_new_pos)) = queue.pop_front() {
                let sym_links: Vec<(String, usize, usize)> = sk
                    .constraints
                    .iter()
                    .filter_map(|c| match c.kind {
                        ConstraintKind::Symmetric { p, q, l } if p == cur_pi => Some((c.id.clone(), q, l)),
                        ConstraintKind::Symmetric { p, q, l } if q == cur_pi => Some((c.id.clone(), p, l)),
                        _ => None,
                    })
                    .collect();
                for (sym_id, other_pi, l) in sym_links {
                    let Some((ax_a, ax_b)) = line_pts(sk, l) else { continue };
                    let Some(mir_pos) = reflect_across_line(cur_new_pos, ax_a, ax_b) else { continue };
                    let Some(mir_ci) = find_mirrored_curve(sk, cur_ci, cur_new_idx, other_pi, l, &seen_curves) else { continue };
                    if let Some(why) = sk.curves.get(mir_ci).and_then(|c| sk.group_refusal(&c.id)) {
                        return Err(bad(cmd, why));
                    }
                    let other_users = sk.curves.iter().filter(|c| c.kind.uses(other_pi)).count();
                    let other_protected =
                        other_pi == 0 || sk.points.get(other_pi).is_some_and(|pt| pt.fixed || pt.link.is_some() || pt.exprs.is_some());
                    seen_curves.insert(mir_ci);
                    if other_users > 1 || other_protected {
                        let other_new_idx = sk.add_point(mir_pos, None)?;
                        if let Some(mcu) = sk.curves.get_mut(mir_ci) {
                            mcu.kind.map_points(&|x| if x == other_pi { other_new_idx } else { x });
                        }
                        add_c(sk, ConstraintKind::Symmetric { p: cur_new_idx, q: other_new_idx, l })?;
                        queue.push_back((mir_ci, other_pi, other_new_idx, mir_pos));
                    } else {
                        if let Some(pt) = sk.points.get_mut(other_pi) {
                            pt.pos = mir_pos;
                        }
                        if let Some(c) = sk.constraints.iter_mut().find(|c| c.id == sym_id) {
                            c.kind = ConstraintKind::Symmetric { p: cur_new_idx, q: other_pi, l };
                        }
                    }
                }
            }
            let new_id = sk.points.get(new_idx).map(|pt| pt.id.clone()).unwrap_or_default();
            Ok((new_id, Vec::new()))
        } else if !coinc_ids.is_empty() {
            sk.constraints.retain(|c| !coinc_ids.contains(&c.id));
            if let Some(pt) = sk.points.get_mut(pi) {
                pt.pos += offset;
            }
            let pid = sk.points.get(pi).map(|pt| pt.id.clone()).unwrap_or_default();
            Ok((pid, coinc_ids))
        } else {
            Err(bad(cmd, "that point is not shared with another curve or coincident constraint"))
        }
    })?;
    reply(cmd, DetachPointResult { point, detached_coincident, sketch: info, param_warnings: Vec::new() })
}

fn unlink_curve_group(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.unlink_curve_group";
    let curve_id = str_(p, "curve").ok_or_else(|| bad(cmd, "missing `curve`"))?.to_owned();
    let kind: CurveGroupKind =
        serde_json::from_value(p.get("kind").cloned().unwrap_or(Value::Null)).map_err(|_| bad(cmd, "`kind` must be `equal` or `parallel`"))?;
    let ((removed, added), info) = edit_solve(s, p, cmd, false, |sk, _| {
        let ci = sk.curve_index(&curve_id).ok_or_else(|| bad(cmd, format!("unknown curve `{curve_id}`")))?;
        super::sketch_group::refuse_members(sk, std::slice::from_ref(&curve_id), cmd)?;
        let matches_kind = |c: &ConstraintKind| match (kind, c) {
            (CurveGroupKind::Equal, ConstraintKind::Equal { a, b }) => Some((*a, *b)),
            (CurveGroupKind::Parallel, ConstraintKind::Parallel { a, b }) => Some((*a, *b)),
            _ => None,
        };
        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); sk.curves.len()];
        let mut incident_ids: Vec<String> = Vec::new();
        for c in &sk.constraints {
            if c.driven {
                continue;
            }
            if let Some((a, b)) = matches_kind(&c.kind)
                && a < sk.curves.len()
                && b < sk.curves.len()
            {
                adj[a].push(b);
                adj[b].push(a);
                if a == ci || b == ci {
                    incident_ids.push(c.id.clone());
                }
            }
        }
        if incident_ids.is_empty() {
            return Err(bad(cmd, format!("curve `{curve_id}` has no matching group constraints")));
        }
        let mut comp: Vec<usize> = Vec::new();
        let mut seen = vec![false; sk.curves.len()];
        let mut q = std::collections::VecDeque::from([ci]);
        seen[ci] = true;
        while let Some(u) = q.pop_front() {
            comp.push(u);
            for &v in &adj[u] {
                if !seen[v] {
                    seen[v] = true;
                    q.push_back(v);
                }
            }
        }
        let mut sub_seen = vec![false; sk.curves.len()];
        sub_seen[ci] = true;
        let mut sub_reps: Vec<usize> = Vec::new();
        for &u in &comp {
            if sub_seen[u] {
                continue;
            }
            sub_reps.push(u);
            sub_seen[u] = true;
            let mut sq = std::collections::VecDeque::from([u]);
            while let Some(x) = sq.pop_front() {
                for &y in &adj[x] {
                    if !sub_seen[y] {
                        sub_seen[y] = true;
                        sq.push_back(y);
                    }
                }
            }
        }
        let removed_set: std::collections::HashSet<&str> = incident_ids.iter().map(String::as_str).collect();
        sk.constraints.retain(|c| !removed_set.contains(c.id.as_str()));
        let mut added_ids: Vec<String> = Vec::new();
        if let Some(&root) = sub_reps.first() {
            for &other in sub_reps.iter().skip(1) {
                let k = match kind {
                    CurveGroupKind::Equal => ConstraintKind::Equal { a: root, b: other },
                    CurveGroupKind::Parallel => ConstraintKind::Parallel { a: root, b: other },
                };
                added_ids.push(add_c(sk, k)?);
            }
        }
        Ok((incident_ids, added_ids))
    })?;
    reply(cmd, UnlinkCurveGroupResult { removed, added, sketch: info, param_warnings: Vec::new() })
}

/// Before a move of sketch `id`'s points in a run a batch evaluates once
/// (`Session::set_defer_edit_refreshes`): evaluates the moves before it when this sketch may read
/// what they changed, through its links or the value of a driven dimension.
fn evaluate_moves_read_by(s: &mut Session, id: u64) -> Result<()> {
    if s.doc.has_driven_params() || super::sketch_project::refresh_reads_model(sketch_store::read(&s.doc, id)?) {
        s.flush_deferred_edits();
    }
    Ok(())
}

/// After such a move: leaves the design to the next move of the run, or evaluates the run. A move
/// on its own is evaluated once the command is done, as any edit is.
fn moved_in_run(s: &mut Session) {
    if s.defers_edit_refresh() && !s.sheet_sketching() {
        s.defer_sketch_move();
    } else {
        s.flush_deferred_edits();
    }
}

fn move_point(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.move_point";
    let to = req_vec2(cmd, p, "to")?;
    if s.sheet_sketching() {
        // Reuse the existing point drag on solved paper coordinates. Only the
        // shared sheet receiver publishes one drawing-local undo step.
        let (_, report) = edit(s, p, cmd, false, |sk, _| {
            let q = point_ref(sk, p.get("point"), cmd, "point")?;
            let _ = drag_entity(sk, Ent::Point(q), &[], to, to, false, None);
            Ok(())
        })?;
        return Ok(json!({"sketch": report}));
    }
    let id = sketch_store::target(s, p, cmd)?;
    evaluate_moves_read_by(s, id)?;
    let state = s.model.result(id).map(|r| r.state.clone());
    let last = state.as_ref().and_then(|state| state.sketch(id));
    let (_, rep) = edit_solved(s, id, false, Analysis::Freedom, |sk, _| {
        let q = point_ref(sk, p.get("point"), cmd, "point")?;
        Ok(((), drag_entity(sk, Ent::Point(q), &[], to, to, false, last).1.solve_again()))
    })?;
    moved_in_run(s);
    reply(cmd, MovePointResult { sketch: rep.as_ref().map(solve_info), param_warnings: Vec::new() })
}

/// `sketch.move_points`: several points, each dragged to its own target, in one edit (one undo
/// step), then solved; each move's point by reference or by `near` (#5961).
fn move_points(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.move_points";
    let moves =
        p.get("moves").and_then(Value::as_array).filter(|m| !m.is_empty()).ok_or_else(|| bad(cmd, "`moves` must be a list of {point | near, to}"))?;
    let tol = match p.get("tolerance") {
        None | Some(Value::Null) => 0.1,
        Some(_) => num(p, "tolerance").filter(|t| *t > 0.0).ok_or_else(|| bad(cmd, "`tolerance` must be a positive length (mm)"))?,
    };
    let id = sketch_store::target(s, p, cmd)?;
    evaluate_moves_read_by(s, id)?;
    let state = s.model.result(id).map(|r| r.state.clone());
    let last = state.as_ref().and_then(|state| state.sketch(id));
    let picks = |sk: &mut Sketch, _: &mut solidcraft_doc::Document| {
        if moves.len() > sk.points.len().max(1) {
            return Err(bad(cmd, "`moves` lists more moves than the sketch has points"));
        }
        // Every point is found before any moves, so `near` reads the sketch as it was.
        let mut picked = Vec::with_capacity(moves.len());
        for (k, m) in moves.iter().enumerate() {
            let to = req_vec2(cmd, m, "to")
                .map_err(|_| bad(cmd, format!("moves[{k}]: `to` must be a point [x, y] of numbers (each below 1e9 in size)")))?;
            let q = match m.get("near") {
                Some(v) => {
                    let at =
                        vec2(v).ok_or_else(|| bad(cmd, format!("moves[{k}]: `near` must be a point [x, y] of numbers (each below 1e9 in size)")))?;
                    let mut d: Vec<(f64, usize)> = (0..sk.points.len()).filter_map(|i| Some((sk.point(i)?.dist(at), i))).collect();
                    d.sort_by(|a, b| a.0.total_cmp(&b.0));
                    match d.as_slice() {
                        [(best, q), rest @ ..] if *best <= tol => {
                            if rest.first().is_some_and(|(next, _)| *next - *best <= 1e-9) {
                                return Err(bad(
                                    cmd,
                                    format!("moves[{k}]: two sketch points are as close to `near` [{}, {}]; name the point", at.x, at.y),
                                ));
                            }
                            *q
                        }
                        _ => return Err(bad(cmd, format!("moves[{k}]: no sketch point within {tol} mm of `near` [{}, {}]", at.x, at.y))),
                    }
                }
                None => point_ref(sk, m.get("point"), cmd, "point")?,
            };
            picked.push((q, to));
        }
        // A point placed by parameters follows them, so it does not move (#16554).
        for (q, _) in &picked {
            if let Some(pt) = sk.points.get(*q)
                && let Some(e) = pt.exprs.as_deref()
            {
                return Err(bad(
                    cmd,
                    format!(
                        "point `{}` is placed by the expression {}, so it follows the parameters and does not move; release it with sketch.constraint.fix {{entity: \"{}\", fixed: false}} first",
                        pt.id,
                        e.describe(),
                        pt.id
                    ),
                ));
            }
        }
        // While a move's step is left unsolved, the last solved state is the one before the first
        // such move: a later move starts from the unsolved sketch.
        let mut solved_before = None;
        for (q, to) in &picked {
            match drag_entity(sk, Ent::Point(*q), &[], *to, *to, false, last).1 {
                Left::MovedFrom(geometry) => {
                    solved_before.get_or_insert(geometry);
                }
                Left::Solved => solved_before = None,
                // The point didn't move.
                Left::Unsolved => {}
            }
        }
        Ok((picked, solved_before.map_or(Left::Unsolved, Left::MovedFrom)))
    };
    let moved = |picked: Vec<(usize, Vec2)>, solved: &Sketch| -> Vec<MovedPoint> {
        let moved = |(q, to): (usize, Vec2)| {
            let point = solved.points.get(q).map(|pt| pt.id.clone());
            let at = solved.point(q);
            MovedPoint { point, to: [to.x, to.y], at: at.map(|a| [a.x, a.y]), reached: at.is_some_and(|a| a.dist(to) <= 1e-6) }
        };
        picked.into_iter().map(moved).collect()
    };
    let (mut moved, rep) = edit_solved_reading(s, id, false, Analysis::Freedom, picks, |out, sk| Ok(moved(out, sk)))?;
    // A point of a rebuilt offset that the offset no longer needs is gone from the sketch.
    let kept = sketch_store::read(&s.doc, id)?;
    for row in &mut moved {
        if row.point.as_deref().is_some_and(|point| kept.point_index(point).is_none()) {
            *row = MovedPoint { point: None, to: row.to, at: None, reached: false };
        }
    }
    moved_in_run(s);
    reply(cmd, MovePointsResult { moved, sketch: rep.as_ref().map(solve_info), param_warnings: Vec::new() })
}

fn drag(s: &mut Session, p: &Value) -> Result<Value> {
    drag_frame(s, p, false).map(|(v, _)| v)
}

fn drag_live(s: &mut Session, p: &Value) -> Result<(Value, Option<crate::LiveEdit>)> {
    drag_frame(s, p, true)
}

/// `sketch.drag`; `live`: one frame of an interactive drag, returned with the sketch to show.
fn drag_frame(s: &mut Session, p: &Value, live: bool) -> Result<(Value, Option<crate::LiveEdit>)> {
    let cmd = "sketch.drag";
    let to = req_vec2(cmd, p, "to")?;
    let from = match p.get("from") {
        None | Some(Value::Null) => to,
        Some(v) => vec2(v).ok_or_else(|| bad(cmd, "`from` must be a point [x, y] of numbers (each below 1e9 in size)"))?,
    };
    if s.sheet_sketching() {
        // The drawing editor publishes a complete gesture once. Live frames remain
        // model-only until the common UI gesture host owns a sheet transaction.
        if live || p.get("live").is_some_and(|v| !v.is_null() && v != &Value::Bool(false)) {
            return Err(bad(cmd, "live sheet drag needs the Drawing pointer gesture host; use a completed non-live sketch.drag edit"));
        }
        let entry = sketch_store::sheet_target(s, p, cmd)?;
        let (moved, report) = edit(s, p, cmd, false, |sk, _| {
            let id = p.get("entity").and_then(Value::as_str).ok_or_else(|| bad(cmd, "entity must be a sketch point or curve"))?;
            let entity = ent(sk, id).ok_or_else(|| bad(cmd, format!("unknown sketch entity `{id}`")))?;
            let companions = match p.get("with") {
                None | Some(Value::Null) => Vec::new(),
                Some(Value::Array(ids)) if ids.len() <= sk.points.len() + sk.curves.len() => ids
                    .iter()
                    .map(|v| {
                        let name = v.as_str().ok_or_else(|| bad(cmd, "with must list sketch point or curve ids"))?;
                        ent(sk, name).ok_or_else(|| bad(cmd, format!("unknown sketch entity `{name}`")))
                    })
                    .collect::<Result<Vec<_>>>()?,
                _ => return Err(bad(cmd, "with must be a bounded list of sketch point or curve ids")),
            };
            let (out, _) = drag_entity(sk, entity, &companions, from, to, false, None);
            Ok(out)
        })?;
        let owner = s.drawing(cmd)?;
        let sketch = &owner.sheet_sketch(entry.sketch).ok_or_else(|| bad(cmd, "the edited sheet sketch no longer exists"))?.sketch;
        let at = moved.at(sketch, from, to);
        let result = json!({"sketch": report, "reached": moved.reached, "at": [at.x, at.y], "retry": moved.retry});
        return Ok((result, None));
    }
    let id = sketch_store::target(s, p, cmd)?;
    // The sketch's report as last evaluated: a live frame keeps its degrees of freedom.
    let state = s.model.result(id).map(|r| r.state.clone());
    let last = state.as_ref().and_then(|state| state.sketch(id));
    let analysis = if live { Analysis::Full } else { Analysis::Freedom };
    let live_driven = measured_now(s);
    let step = |sk: &mut Sketch, doc: &mut solidcraft_doc::Document| {
        let r = p.get("entity").and_then(Value::as_str).ok_or_else(|| bad(cmd, "`entity` must be a sketch point or curve"))?;
        let e = ent(sk, r).ok_or_else(|| bad(cmd, format!("unknown sketch entity `{r}`")))?;
        let with = match p.get("with") {
            None | Some(Value::Null) => Vec::new(),
            Some(v) => {
                let ids = v.as_array().ok_or_else(|| bad(cmd, "`with` must be a list of sketch point or curve ids"))?;
                if ids.len() > sk.points.len() + sk.curves.len() {
                    return Err(bad(cmd, "`with` lists more entities than the sketch has"));
                }
                ids.iter()
                    .map(|v| {
                        let r = v.as_str().ok_or_else(|| bad(cmd, "`with` must be a list of sketch point or curve ids"))?;
                        ent(sk, r).ok_or_else(|| bad(cmd, format!("unknown sketch entity `{r}`")))
                    })
                    .collect::<Result<Vec<_>>>()?
            }
        };
        if sk.closed_group_with(r).is_none()
            && let Some(link) = super::sketch_create::text_link(sk, r).map(str::to_owned)
        {
            let moving = sk.link_points(&link).into_iter().filter_map(|i| sk.point(i).map(|p| (i, p))).collect();
            super::sketch_create::move_text(sk, &link, to - from, 0.0, Vec2::ZERO)?;
            return Ok((drag::Dragged { reached: 1.0, moving, ..Default::default() }, Left::Unsolved));
        }
        // The held solves work on the dimensions' current values (a solved step applies them).
        doc.apply_dimension_values(&doc.param_values_with(live_driven.as_ref()).0, sk)?;
        let (d, left) = drag_entity(sk, e, &with, from, to, live, last);
        // A live frame's held solve is its only one; otherwise the sketch's own solve reports
        // its degrees of freedom.
        Ok((d, if live && last.is_some() { left } else { left.solve_again() }))
    };
    // Lines retain the grabbed material point through rotation. Other entities report how the
    // moving point that got furthest toward `to` moved (`Dragged::at`).
    let grabbed = |d: drag::Dragged, sk: &Sketch| (d.at(sk, from, to), d);
    let ((at, d), rep) = edit_solved_reading(s, id, false, analysis, step, |out, sk| Ok(grabbed(out, sk)))?;
    let rep = rep.or_else(|| last.map(|ss| SolveReport { status: solidcraft_sketch::SolveStatus::Solved, failing: Vec::new(), ..ss.report.clone() }));
    let out = reply(
        cmd,
        DragResult { sketch: rep.as_ref().map(solve_info), reached: d.reached, at: [at.x, at.y], retry: d.retry, param_warnings: Vec::new() },
    )?;
    Ok((out, rep.filter(|_| live).map(|report| crate::LiveEdit { sketch: id, report })))
}

/// Ends a live drag: the snap constraint it let go on, if any, then one evaluation of the model.
/// It reads the model only before the sketch it edits (never stale), so `execute` does not
/// evaluate first.
fn drag_end(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.drag_end";
    // The drag ends here, also when the design does not change (#25965).
    s.live_drag = false;
    let id = sketch_store::target(s, p, cmd)?;
    let start = s.doc.clone();
    let mut constraint = Value::Null;
    if let Some(c) = p.get("constraint").filter(|c| !c.is_null()) {
        let name = c.get("command").and_then(Value::as_str).unwrap_or_default();
        let spec = super::find_command(name)
            .filter(|spec| spec.id.starts_with("sketch.constraint."))
            .ok_or_else(|| bad(cmd, "`constraint.command` must be a sketch.constraint.* command"))?;
        let params = crate::step_params(c)?;
        // A constraint that cannot be added (it would over-constrain the sketch) is not kept.
        constraint = spec.run_nested(s, &params).unwrap_or_else(|e| {
            s.doc = start.clone();
            json!({"error": e.to_string()})
        });
    }
    // A new constraint changed the document: `execute` evaluates the model after this.
    if !std::sync::Arc::ptr_eq(&start, &s.doc) {
        let sketch = constraint.get("sketch").and_then(|solve| serde_json::from_value(solve.clone()).ok());
        return reply(cmd, DragEndResult { constraint, sketch, param_warnings: Vec::new() });
    }
    if s.model.is_stale() {
        s.refresh();
    }
    let sketch = s.model.result(id).and_then(|r| r.state.sketch(id)).map(|ss| solve_info(&ss.report));
    reply(cmd, DragEndResult { constraint, sketch, param_warnings: Vec::new() })
}

/// The Sketch Palette options of a sketch, by their palette names (true = shown / on).
fn options_of(v: &solidcraft_sketch::SketchView) -> SketchOptions {
    SketchOptions {
        show_profile: !v.hide_profile,
        show_points: !v.hide_points,
        show_dimensions: !v.hide_dimensions,
        show_constraints: !v.hide_constraints,
        show_projected: !v.hide_projected,
        show_construction: !v.hide_construction,
        show_control_polygons: !v.hide_control_polygons,
        grid: !v.hide_grid,
        snap: !v.no_snap,
        slice: v.slice,
        sketch_3d: v.three_d,
    }
}

fn sketch_options(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.options";
    let keys = [
        "show_profile",
        "show_points",
        "show_dimensions",
        "show_constraints",
        "show_projected",
        "show_construction",
        "show_control_polygons",
        "grid",
        "snap",
        "slice",
        "sketch_3d",
    ];
    if let Some(o) = p.as_object()
        && let Some(k) = o.keys().find(|k| *k != "sketch" && !keys.contains(&k.as_str()))
    {
        return Err(bad(cmd, format!("unknown option `{k}`")));
    }
    let set = |k: &str| bool_(p, k);
    if keys.iter().all(|k| set(k).is_none()) {
        let sk = sketch_store::read_for_command(s, p, cmd)?;
        let options = OptionsReply::Read { options: options_of(&sk.view) };
        return reply(cmd, OptionsResult { options, param_warnings: Vec::new() });
    }
    if s.sheet_sketching() && (set("slice") == Some(true) || set("sketch_3d") == Some(true)) {
        return Err(bad(cmd, "slice and 3D sketch options are model-only"));
    }
    let (v, info) = edit_solve(s, p, cmd, false, |sk, _| {
        let v = &mut sk.view;
        let put = |k: &str, flag: &mut bool, shown_means_off: bool| {
            if let Some(b) = set(k) {
                *flag = if shown_means_off { !b } else { b };
            }
        };
        put("show_profile", &mut v.hide_profile, true);
        put("show_points", &mut v.hide_points, true);
        put("show_dimensions", &mut v.hide_dimensions, true);
        put("show_constraints", &mut v.hide_constraints, true);
        put("show_projected", &mut v.hide_projected, true);
        put("show_construction", &mut v.hide_construction, true);
        put("show_control_polygons", &mut v.hide_control_polygons, true);
        put("grid", &mut v.hide_grid, true);
        put("snap", &mut v.no_snap, true);
        put("slice", &mut v.slice, false);
        put("sketch_3d", &mut v.three_d, false);
        Ok(options_of(v))
    })?;
    reply(cmd, OptionsResult { options: OptionsReply::Changed { options: v, sketch: info }, param_warnings: Vec::new() })
}

/// Give a sketch a colour of its own, or take it away (#18115). Only display reads it, so the
/// model is not evaluated again (evaluation leaves it out of the sketch's fingerprint).
fn set_color(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.set_color";
    if s.sheet_sketching() {
        return Err(bad(cmd, "sketch colours are for the model's sketches"));
    }
    let color = match p.get("color") {
        None | Some(Value::Null) => None,
        Some(v) => {
            Some(crate::cmd::inspect::color_param(v).ok_or_else(|| bad(cmd, "color must be \"#rrggbb\" or [r, g, b] with values from 0 to 255"))?)
        }
    };
    let id = sketch_store::target(s, p, cmd)?;
    if sketch_store::read(&s.doc, id)?.view.color != color {
        sketch_store::update(s, id, |_, _, sk| {
            sk.view.color = color;
            Ok(())
        })?;
    }
    reply(cmd, SetColorResult { sketch: id, color, param_warnings: Vec::new() })
}

fn chain_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.chain";
    let sk = sketch_store::read_for_command(s, p, cmd)?;
    let c = curve_ref(&sk, p.get("curve"), cmd, "curve")?;
    reply(cmd, ChainResult { curves: ids_of(&sk, &sk.chain(c)), param_warnings: Vec::new() })
}

fn solve_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.solve";
    if s.sheet_sketching() {
        let entry = sketch_store::sheet_target(s, p, cmd)?;
        let solved = s.drawing(cmd)?.open_sheet_sketch(&s.doc, entry.sketch)?;
        let profiles = solidcraft_sketch::find_drawn_profiles(&solved.sketch).len();
        return Ok(json!({
            "status": solved.report.status,
            "dof": solved.report.shown_dof(),
            "planar_dof": solved.report.dof,
            "failing": solved.report.failing,
            "wires_solve": Value::Null,
            "profiles": profiles,
        }));
    }
    let id = sketch_store::target(s, p, cmd)?;
    let st = s.model.state();
    let ss = st.sketch(id).ok_or_else(|| EngineError::Other("the sketch has not been evaluated".into()))?;
    let (status, dof, planar_dof) = (ss.report.status.into(), ss.report.shown_dof(), ss.report.dof);
    let (failing, profiles) = (ss.report.failing.clone(), ss.profiles.len());
    let wires_solve = serde_json::to_value(&ss.report.wires).unwrap_or_default();
    reply(cmd, SolveResult { status, dof, planar_dof, failing, wires_solve, profiles, param_warnings: Vec::new() })
}

#[cfg(test)]
#[path = "sketch_ux_tests.rs"]
mod ux_tests;

#[cfg(test)]
#[path = "sketch_drag_live_tests.rs"]
mod drag_live_tests;
#[cfg(test)]
#[path = "sketch_infinite_tests.rs"]
mod infinite_tests;
