//! T-spline Surface (#446): a sheet shaped by a grid of control points, where a square of the grid
//! can be split on its own. `surface.tspline` makes a flat grid on a plane;
//! `surface.tspline.move_points` moves control points, `surface.tspline.split` splits grid squares
//! in four (or with `cut`, in two, along or across the row they make) and `surface.tspline.merge`
//! makes squares that form a rectangle one. The edits change the saved T-spline through
//! `timeline.edit`, so they share its write, its refresh and its refusal of a result that does not
//! build. The T-spline maths is solidcore's; the saved form and its edits are
//! `solidcraft_doc::tspline_surface`.
//!
//! `surface.tspline.attach` ties a side of the cage to a chain of another body's edges at G0, G1
//! or G2, or to sketch curves (planar or 3D) at G0, `surface.tspline.detach` unties it, and
//! `surface.tspline.continue` pins which face an attached edge with two faces continues. A body or
//! a sketch made after the T-spline in the timeline is refused, naming it, with the tip to move the
//! T-spline after it; the timeline is never reordered for the user.
//!
//! `surface.tspline.edge_order` gives one edge of an attached side's chain of edges its own
//! continuity (per-edge orders): the side is then tangent along some edges and
//! only touching along others, eased from one order to the next over about one cage square. The
//! edge is kept by its persistent name, as the chain's are; the side's own order takes the edge's
//! away again. A side along sketch curves takes Touch only. The net lists every edge of the
//! attached chains with the order it is met at (`chain_edges`). Where an edge has its own order,
//! the points the side locks are the build's, per piece of the chain, not the side's rows.
//!
//! `surface.tspline.weight` changes control points' weights, by one factor or each to a value,
//! within 1/8 to 8; `surface.tspline.weight_range` gives the factors that keep the cage well
//! formed, which the editor's weight ring clamps its drag to. With a side attached, every edit starts from the cage
//! as the sheet shown fits it (a rebuild fits the locked rows to the chains as they are now and
//! saves nothing), saves the cage as fitted after it, and a move refuses the points the
//! attachment locks; the net shows that same fitted cage.
//!
//! A cage may have several charts: its squares are named in their chart
//! (`{chart, at}`, as the net lists them), and a side is a chart's side. A side of such a sheet is
//! a run of chart sides between two corners of the sheet (a polygon's side is two kites' sides):
//! attach, detach and continue take any chart side of it (`chart` beside `side`) and name it as it
//! is saved, by the run's lowest chart (`Definition::sheet_run`), which their replies give back
//! (`side`) and the net lists with each sheet side (`run`).
//!
//! `surface.tspline` with `sides` (3 to 8, 4 being the rectangle) makes a polygon of one chart per
//! side round a star point. The net lists the star points and the sheet's sides; a split of a
//! square in a star point's rings splits the rings round it, and the reply names that star point
//! (`round_star`).
//!
//! `surface.tspline.fill` fills an opening: the picked edges' loop laid out as
//! a cage by the kernel, started smooth inside, met at each edge at its order and, with `join` (the
//! default), sewn into their body, which keeps its name. It is checked by building it before the
//! feature is added, so a refusal leaves the design as it was, in the kernel's words. A fill saves
//! its rim and each free point's offset from the start (`solidcraft_doc::tspline_surface::Start`):
//! a move changes the moved points' offsets with them; a split, a split in two, a merge or a weight
//! change keeps the absolute points and rebases (`solidcraft_doc::tspline_surface::rebase_fill`:
//! the start solved again on the new grid, the offsets taken from it), so the shape does not move
//! at the edit. `surface.tspline.join` sews the fill in or takes it out. A fill's sides follow its
//! rim, so attach, detach and continue refuse it, and the net lists them as attached.
//! `surface.tspline.edge_order` changes how a fill or a replacement meets its edges: one edge, a
//! side's, or all of them. The cage keeps its layout and, once shaped, its points
//! (`write_reordered`); an unshaped one takes the start of its new orders.
//!
//! `surface.tspline.replace` replaces a face: the kernel lays a cage out on the
//! face's loops, fits it to the face and sews it back in its place; the reply adds how closely it
//! follows the old face (`fit`). It is saved and edited as a fill is, always sewn in (its face kept
//! by name in `sewn.face`), so `surface.tspline.join` refuses it.

use serde_json::{Value, json};
use solidcraft_doc::forms::Placement;
use solidcraft_doc::tspline_surface::{
    self as ts, AttachTo, AttachedCurve, Attachment, DEGREES, Definition, EdgeOrder, Edited, MAX_CHAIN_PICKS, MAX_POINTS, MAX_SIZE, MAX_SPANS,
    MarkClass, Rim, RimCorner, SIDES, Sewn, Side, Start, StartKind, WeightChange,
};
use solidcraft_doc::{BodyName, FeatureKind, PlaneRef, Position, SketchId};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::Construction;
use solidcraft_kernel::Continuity;
use solidcraft_kernel::api::{Vec2, Vec3};
use solidcraft_kernel::tspline::{
    BAND_LEAST, BAND_MOST, FILL_SPANS, TAddedLine, TAttached, TDir, TFillFamily, TFillSide, TFilled, TFlip, TRowCut, TSeam,
};

use super::CommandSpec;
use super::features::{add_feature, add_feature_local, plane_param};
use crate::params::bad;
use crate::schema::features::FeatureResult;
use crate::schema::surface_tspline::{
    AttachCurve, AttachParams, ContinueParams, DetachParams, EdgeOrderParams, FillParams, JoinParams, MovePointsParams, NetParams, ReplaceParams,
    SplitCut, SplitParams, SquarePick, SquaresParams, TsplineAttached, TsplineChainEdge, TsplineClosedLine, TsplineEdited, TsplineFillHold,
    TsplineFillLayout, TsplineFillResult, TsplineFillSeam, TsplineFillStar, TsplineFlip, TsplineNet, TsplineParams, TsplineReplaceFit,
    TsplineReplaceResult, TsplineSheetSide, TsplineSide, TsplineSquare, TsplineStar, TsplineWeightRange, WeightParams, WeightRangeParams,
};
use crate::schema::surface_tspline::{BandParams, MarkParams, TsplineBand, TsplineFillContinuity, TsplineFillMark};
use crate::schema::types::Point3;
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CREATE: TypedContract<TsplineParams> = TypedContract::new();
const MOVE: TypedContract<MovePointsParams> = TypedContract::new();
const SPLIT: TypedContract<SplitParams> = TypedContract::new();
const SQUARES: TypedContract<SquaresParams> = TypedContract::new();
const NET: TypedContract<NetParams> = TypedContract::new();
const ATTACH: TypedContract<AttachParams> = TypedContract::new();
const DETACH: TypedContract<DetachParams> = TypedContract::new();
const CONTINUE: TypedContract<ContinueParams> = TypedContract::new();
const EDGE_ORDER: TypedContract<EdgeOrderParams> = TypedContract::new();
const WEIGHT: TypedContract<WeightParams> = TypedContract::new();
const WEIGHT_RANGE: TypedContract<WeightRangeParams> = TypedContract::new();
const FILL: TypedContract<FillParams> = TypedContract::new();
const JOIN: TypedContract<JoinParams> = TypedContract::new();
const REPLACE: TypedContract<ReplaceParams> = TypedContract::new();
const BAND: TypedContract<BandParams> = TypedContract::new();
const MARK: TypedContract<MarkParams> = TypedContract::new();

/// What a move of a locked point is told.
const LOCKED: &str = "a locked point follows its attachment: detach the side to move it";
/// What a move of a point a fill's rim locks is told.
const LOCKED_FILL: &str = "This point follows the fill's rim, so it doesn't move. Tip: move a point inside the fill.";
/// What attach, detach, continue and band are told for a fill or a replacement.
const FILL_SIDES: &str = "This T-spline's sides are attached to the edges it was made on, and stay so. Tip: change how they meet them with their Continuity (surface.tspline.edge_order).";
/// What a linear fill or replacement is told of an order above Touch.
const LINEAR_FILL: &str = "A linear T-spline meets its edges at Touch (g0) only. Tip: make it again with degree 3 for Tangent or Curvature.";
/// What a change of continuity is told that would leave no control point free.
const NO_ROOM: &str = "This grid is too coarse for that continuity: its sides would hold every control point, and the surface could swing far off. Tip: split all its squares in four first, then change the continuity.";
/// The order that lets a replacement meet its edges as the old face did.
const AS_FACE: &str = "as_face";
/// What an attachment to edges and curves at once is told.
const MIXED: &str = "A side attaches to a body's edges or to sketch curves, not both. Tip: include the edges in a 3D sketch (Include 3D Geometry) and pick them there with the curves.";

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("surface.tspline", "T-spline Surface", crate::checked!("surface.tspline", create))
        .begins_edit()
        .at("SURFACE", "CREATE")
        .icon("surface_tspline")
        .contract(&CREATE)
        .output(output_schema_for::<FeatureResult>)
        .params(
            concat!("size: [width, height] in mm along the plane's x and y; plane?: an origin plane, a construction plane, or {origin, x_dir, y_dir} / {origin, normal} (default XY); spans?: [along x, along y] grid squares, 1 to 64 each (default [4, 4]); degree?: 1|3 (default 3: smooth; 1: flat squares with creases between); centred?: bool (default true: the grid's middle on the plane's origin; false: its corner); sides?: 3 to 8 (default 4, the rectangle; another number makes a regular polygon inscribed in the size's ellipse, a corner along +y, of one chart per side round a star point at its middle, each a kite of spans[0] × spans[0] squares, spans[1] not read; a cubic polygon needs 2 spans or more). A flat sheet whose control points you then move (`surface.tspline.move_points`) and whose squares you split (`surface.tspline.split`) and merge (`surface.tspline.merge`)", feature_common_doc!()),
        ),
    CommandSpec::new("surface.tspline.move_points", "Move T-spline Points", crate::checked!("surface.tspline.move_points", move_points))
        .icon("surface_tspline")
        .contract(&MOVE)
        .output(output_schema_for::<TsplineEdited>)
        .params(
            "feature: id|name of a T-spline Surface; points: [[x,y,z]] world points, each picking the control point nearest it; by?: [dx,dy,dz] mm, one move for every picked point; to?: [[x,y,z]] one world point per pick, where it goes (give `by` or `to`). The grid does not change.",
        ),
    CommandSpec::new("surface.tspline.split", "Split T-spline Squares", crate::checked!("surface.tspline.split", split))
        .icon("surface_tspline_split")
        .contract(&SPLIT)
        .output(output_schema_for::<TsplineEdited>)
        .params(
            "feature: id|name of a T-spline Surface; squares: [[s, t] | {chart, at: [s, t]}] parameter points, each inside a grid square to split in four ([s, t] is in chart 0, a cage's only chart unless it has several; grid line k of a new grid has knot value k, so square (i, j) holds [i + 0.5, j + 0.5]). A cross goes in each square and nowhere else: the new points sit on the cage, halfway along the square's sides and at its middle, and no other point moves. The surface changes near the split, its outline included. cut?: both|lengthwise|crosswise (default both, in four): lengthwise and crosswise cut each square in two instead, by one line through its middle along or across the row the squares make (the way picked neighbours lie, beside it or across a join; for a square with none, along its longer pair of sides as the cage measures them), its 2 points halfway along the square's sides, so a row of squares beside an edge cut lengthwise gains one row of points parallel to it and no line across; squares that make a block (two wide or more, an L, the whole grid) are all cut the same way, lengthwise along the block's longer direction as the cage measures it and crosswise across it, so a whole tall grid cut crosswise doubles its rows; a block that turns round a star point is refused, naming a square. A square in a star point's rings (a net square with `star` set) splits every square within two rings of its cluster's star points instead (once per cluster with a cut), and the cage is closed to analysis-suitability after it; the reply's `round_star` names each such star point and `closed` the lines added.",
        ),
    CommandSpec::new("surface.tspline.merge", "Merge T-spline Squares", crate::checked!("surface.tspline.merge", merge))
        .icon("surface_tspline_merge")
        .contract(&SQUARES)
        .output(output_schema_for::<TsplineEdited>)
        .params(
            "feature: id|name of a T-spline Surface; squares: [[s, t] | {chart, at: [s, t]}] parameter points, one inside each of two or more grid squares of one chart that together make a rectangle. The grid lines inside it go, with their points; no other point moves, so merging a split square's four quarters gives back the grid before the split. One square in a star point's rings is enough: it merges the cluster's last ring split back, and is refused, naming the star point, when it cannot. With a side attached, a merge of part of a line that runs on through the side's band, which the side's rule would put straight back, is refused with a tip rather than kept as a change that changes nothing.",
        ),
    CommandSpec::new("surface.tspline.net", "Read T-spline Net", crate::checked!("surface.tspline.net", read_net))
        .icon("surface_tspline")
        .noundo()
        .read_only()
        .contract(&NET)
        .output(output_schema_for::<TsplineNet>)
        .params(
            "feature: id|name of a T-spline Surface. Returns its control points in world coordinates (with a side attached, as the sheet shown fits them to the chains), the net's lines between them, and each grid square a refinement can split, by the parameter point at its middle and the surface's point there, with its chart and the star point in whose rings it lies (null elsewhere); stars: [{point, valence}], the star points, none unless the cage has several charts; sides: [{chart, side, run, points}], the sheet's sides, each chart side not joined to another with the cage points along it and run: {chart, side}, the side of the sheet it lies on as attach names it (chart sides with the same run are one side of the sheet; null for a loop round a ring, which does not attach yet); locked: one flag per point, set where an attached side sets the point; weights: one per point; attached: [{chart, side, order, to: edges|curves}]; flips: [{chart, side, at, into, faces: [continued, other], pinned}], one per attached edge with two faces at g1 and g2 (the face it continues), in world coordinates; chain_edges: [{chart, side, at, order, own}], every edge of the attached chains of edges once, at its middle in world coordinates, with the order the side meets it at, own where surface.tspline.edge_order gave it one; attachable: [body names], the bodies a side may attach to, those in the model before the feature in the timeline; attachable_sketches: [sketch ids], the sketches whose curves a side may attach to, likewise.",
        ),
    CommandSpec::new("surface.tspline.attach", "Attach T-spline Side", crate::checked!("surface.tspline.attach", attach))
        .icon("surface_tspline")
        .contract(&ATTACH)
        .output(output_schema_for::<TsplineEdited>)
        .params(
            "feature: id|name of a T-spline Surface; side: s0|s1|t0|t1 (s0 the first grid line along s, s1 the last; t0, t1 the same along t); chart?: the chart whose side it is (default 0; on a cage of several charts, any chart side of a side of the sheet names the whole side, a run of chart sides between two corners of the sheet, saved and replied as `side: {chart, side}` by the run's lowest chart, as the net's `sides[].run`); edges?: [[x,y,z]] world points on an open chain of another body's edges, one or more per edge (left out, an attached side keeps its body, edges and pinned faces and only its order changes; a side not attached needs them); order: g0|g1|g2 (g0: the side runs along the chain; g1: also tangent to the faces beside it; g2: also matching their curvature; the orders the kernel builds, g0 only where the cage is linear across the side: s0 and s1 by its degree along s, t0 and t1 along t, and g0 only for sketch curves); body?: the body whose edges they are (default: the body with an edge at the first point); it must be in the model before the T-spline in the timeline (the net's `attachable`): a body made after it is refused, naming the feature that makes it, and the T-spline is never moved for you; curves?: [{sketch: id|name, curve: id}] sketch curves (planar or 3D) the side runs along at g0, in place of `edges` and `body` (not both), in any order and either way round, running end to end as one open chain, each sketch in the model before the T-spline (the net's `attachable_sketches`), each curve kept by its sketch and id so the side follows edits of the sketch. Sets or replaces that side's attachment. The cage is refined where the side needs it (the surface does not change), then the points along the side are fitted to the chain and saved as fitted; they follow the chain on every rebuild and are locked against moves. The chain's edges are kept by their persistent names, as a fillet keeps its edges, so the side follows any change that keeps them; an edge that is gone fails the sheet, asking for the side's edges to be picked again.",
        ),
    CommandSpec::new("surface.tspline.detach", "Detach T-spline Side", crate::checked!("surface.tspline.detach", detach))
        .icon("surface_tspline")
        .contract(&DETACH)
        .output(output_schema_for::<TsplineEdited>)
        .params(
            "feature: id|name of a T-spline Surface; side: s0|s1|t0|t1, an attached side; chart?: its chart (default 0; any chart side of the side of the sheet, as for attach). Unties it: its points stay where the sheet shown has them, fitted to the chain as it is now, and can be moved again.",
        ),
    CommandSpec::new("surface.tspline.continue", "Choose T-spline Continued Face", crate::checked!("surface.tspline.continue", continue_face))
        .icon("surface_tspline")
        .contract(&CONTINUE)
        .output(output_schema_for::<TsplineEdited>)
        .params(
            "feature: id|name of a T-spline Surface; side: s0|s1|t0|t1, a side attached at g1 or g2; chart?: its chart (default 0; any chart side of the side of the sheet, as for attach); edge: [x,y,z] world point near an edge of its chain with two faces beside it (the edge whose widget in surface.tspline.net's flips is nearest); face: [x,y,z] a world point near the face that edge should continue (the nearer of its two), or null to clear the pin and let the edge continue the face chosen automatically.",
        ),
    CommandSpec::new("surface.tspline.edge_order", "Set T-spline Edge Continuity", crate::checked!("surface.tspline.edge_order", edge_order))
        .icon("surface_tspline")
        .contract(&EDGE_ORDER)
        .output(output_schema_for::<TsplineEdited>)
        .params(
            "feature: id|name of a T-spline Surface; side: s0|s1|t0|t1, a side attached to a body's edges; chart?: its chart (default 0; any chart side of the side of the sheet, as for attach); edge: [x,y,z] world point on an edge of its chain (the net's chain_edges[].at); order: g0|g1|g2 (or as_face, below), how the side meets the faces beside that edge alone (the orders attach builds; g1 and g2 where the cage is cubic across the side). The side is eased from one edge's order to the next over about one cage square past the vertex between them, so it stays smooth there; every other edge keeps its order. The side's own order takes the edge's own order away. The edge is kept by its persistent name, as the chain's edges are, so it keeps its order through upstream changes that keep it, and an edge the chain no longer holds loses it. A side along sketch curves takes g0 only: a higher order is refused with the reason. For a T-spline made by surface.tspline.fill or surface.tspline.replace, whose sides are always attached, `side` and `edge` may be left out: with `edge`, that edge of the opening or face alone changes; with `side` alone, every edge along that side; with neither, all of them. An edge is changed whole, also where a mark cuts it between two sides. order as_face lets a replacement meet its edges as the old face did (one edge or side only while the rest follow it: the net's fill_continuity.order is as_face). The layout stays; points you moved keep their places wherever they stay free, and the reply's refitted counts those that could not (g2 holds the first inner row too, g1 only the edge); an unshaped surface takes the smooth start of its new orders. Refused where the grid is so coarse that the sides would hold every point (split its squares first).",
        ),
    CommandSpec::new("surface.tspline.band", "Set T-spline Continuity Band", crate::checked!("surface.tspline.band", band))
        .icon("surface_tspline")
        .contract(&BAND)
        .output(output_schema_for::<TsplineEdited>)
        .params(
            "feature: id|name of a T-spline Surface; side: s0|s1|t0|t1, a side attached to a body's edges at g1 or g2; chart?: its chart (default 0; any chart side of the side of the sheet, as for attach); band: a fraction of the first cell from 0.1 to 0.5 (a thin band: the side's change of tangent, and curvature, stays within it, and outside it the sheet keeps the cage's shape), or \"spread\" (the cage's own reach, about two cells at g1, three at g2), which a side takes unless a thin band is asked for. A thin band that has no room on the grid, because a star point stands too near the side, is refused and changes nothing: split the squares beside the edge or round the star point first, or use spread. Where a later edit takes the room away, the side is built spread, says so in the feature's note, and takes its thin band again once it fits. At g2 a thin side's first inner row is free: its tangent handle. The band's lines are derived on every rebuild, never saved in the cage; the net lists each side's band (bands) with its width in mm, its tightest radius and its inner edge. A thin band can bend tightly: its radius is measured, never refused.",
        ),
    CommandSpec::new("surface.tspline.weight", "Weight T-spline Points", crate::checked!("surface.tspline.weight", weight))
        .icon("surface_tspline")
        .contract(&WEIGHT)
        .output(output_schema_for::<TsplineEdited>)
        .params(
            "feature: id|name of a T-spline Surface; points: [[x,y,z]] world points, each picking the control point nearest it (not one an attached side locks); by?: one factor for every picked point's weight, more than 0 (above 1 pulls the surface towards the points, below 1 loosens it); to?: [w] one new weight per pick (give `by` or `to`). Weights go from 1/8 to 8, the hidden frame points' included; surface.tspline.weight_range gives the factors that keep the cage well formed. Each point keeps its place; the hidden frame points beyond the edge take their share, so the sheet's edge follows its edge points. The grid does not change.",
        ),
    CommandSpec::new("surface.tspline.weight_range", "Read T-spline Weight Range", crate::checked!("surface.tspline.weight_range", read_weight_range))
        .icon("surface_tspline")
        .noundo()
        .read_only()
        .contract(&WEIGHT_RANGE)
        .output(output_schema_for::<TsplineWeightRange>)
        .params(
            "feature: id|name of a T-spline Surface; points: [[x,y,z]] world points, each picking the control point nearest it (not one an attached side locks). Returns {min, max}: the factors surface.tspline.weight's `by` may scale those points' weights by, every weight staying within 1/8 to 8 and the cage well formed (exact to rounding).",
        ),
    CommandSpec::new("surface.tspline.fill", "Fill Opening", crate::checked!("surface.tspline.fill", fill))
        .begins_edit()
        .icon("surface_tspline")
        .contract(&FILL)
        .output(output_schema_for::<TsplineFillResult>)
        .params(
            concat!("edges: [[x,y,z]] world points on the edges round one opening of one body, one or more per edge, in any order (open edges of a sheet, or a solid's edges round a pocket or a hole), each kept by its persistent name; the loops they make are the opening's rim and, inside it, its holes (an island in a pocket), told apart by how they nest; body?: the body whose edges they are (default: the body with an edge at the points), in the model before the feature; order?: g0|g1|g2 (default g1, tangent to the faces beside the rim; g0 for a linear cage); orders?: [{edge: [x,y,z], order}] rim edges with their own continuity, eased from one to the next over about one cage square; corners?: [{at: [x,y,z], as: corner|straight}] marks on rim edges, each made a vertex of the layout (corner: a corner there, or where the rim runs on smoothly a turn of the grid; straight: a corner made straight), kept by their edges' names (surface.tspline.mark changes them later); spans?: 2 to 16 cage squares along each side of a region (default 2; the layout may raise it, an O-grid or a lens to 3, and to 4 where an edge is g1 and the layout has star points); degree?: 1|3 (default 3; 1: flat squares, g0 only); join?: bool (default true: the fill is sewn into the body, which keeps its name, and a lid on a solid's pocket fills the pocket; false: a sheet of its own). The kernel lays the cage out for the loop's corners (one region for four corners, a fan round a star point for more, an O-grid for none, a ring round one hole, pieces round more), starts it smooth inside and meets the rim exactly at each edge's order. Refused, in the kernel's words with a way out: edges that do not close loops, separate openings at once (fill each on its own), a hole touching the rim or loops whose outlines meet, a rim over several bodies, a cusp or slit, a rim with one corner, a corner the fill can't leave smoothly, a rim edge it can't be sewn along with join. Returns the feature, layout {family (o_grid, corner_ring, lens, fan, one_chart, cut, ring, pieces), charts, stars: [{at, valence}], corners, splits, split_vertices, passed_reflex, degenerate_corners: [{at, holds}]} and seams: [{chart, side, exact, gap, angle_deg}]", feature_common_doc!()),
        ),
    CommandSpec::new("surface.tspline.replace", "Replace Face with T-spline", crate::checked!("surface.tspline.replace", replace))
        .begins_edit()
        .icon("surface_tspline")
        .contract(&REPLACE)
        .output(output_schema_for::<TsplineReplaceResult>)
        .params(
            concat!("face: [x,y,z] a world point on the face to replace, kept by its persistent name; body?: the body whose face it is (default: the body with a face at the point), in the model before the feature; order?: g0|g1|g2, how the new surface meets the faces beside every edge (default: as the old face did, g1 where it met its neighbour smoothly, g0 elsewhere; g0 for a linear cage); orders?: [{edge: [x,y,z], order}] edges of the face with their own continuity; spans?: 2 to 16 cage squares along each side of a region (default 4: more follow the old face more closely); degree?: 1|3 (default 3). The kernel lays a cage out on the face's loops (its outer loop and its holes), starts it smooth, fits it to the face, meets the neighbours at each edge's order and sews it back in the face's place, so a solid stays closed; the old face is gone and the new surface is a T-spline whose cage can be shaped. Refused, in the kernel's words with a way out: a face that wraps round its surface's seam (a whole cylinder side: split it first), a pole or a cone's tip, an open edge (use surface.tspline.fill), loops that touch, a corner the surface can't leave smoothly. Returns the feature, layout and seams as surface.tspline.fill, and fit {worst, mean, stations, left_out, text}: the distance from the new surface to the old face, measured at stations, in mm, and the worst in the design's unit", feature_common_doc!()),
        ),
    CommandSpec::new("surface.tspline.mark", "Mark T-spline Fill Rim", crate::checked!("surface.tspline.mark", mark))
        .icon("surface_tspline")
        .contract(&MARK)
        .output(output_schema_for::<TsplineEdited>)
        .params(
            "feature: id|name of a T-spline Surface made by surface.tspline.fill; at: [x,y,z] a world point on a rim edge, the mark there or where a new one goes (the edge's point nearest it); as: corner|straight|none. corner makes the place a corner of the layout, and where the rim runs on smoothly a turn of the grid (a split point there: four on a round hole give a symmetric O-grid with a star point per bend); straight makes a corner of the rim straight; none takes the mark at `at` away; to?: [x,y,z] a world point on a rim edge to move the mark at `at` to, as one edit, `as` (corner or straight) what it makes there (where `at` has no mark, a turn or corner the layout chose, a new mark goes at `to`). A mark changes the layout, so the fill is laid out again from its rim: its cage is the new start, and shaping it had is lost. Refused, in the kernel's words: a mark off the rim, two marks on one point (a move onto another mark too), a layout the marks make that the kernel does not take.",
        ),
    CommandSpec::new("surface.tspline.join", "Join T-spline Fill", crate::checked!("surface.tspline.join", join))
        .icon("surface_tspline")
        .contract(&JOIN)
        .output(output_schema_for::<TsplineEdited>)
        .params(
            "feature: id|name of a T-spline Surface made by surface.tspline.fill; join: bool, true to sew the fill into the body of its rim (the body keeps its name), false to keep it a sheet of its own. The fill keeps its shape either way.",
        ),
];

/// `surface.tspline`: a flat grid on a plane.
fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.tspline";
    let q: TsplineParams = crate::schema::read(cmd, p)?;
    if q.size.iter().any(|w| !(w.is_finite() && *w > 0.0 && *w <= MAX_SIZE)) {
        return Err(bad(cmd, format!("`size` must be a width and a height, each more than 0 and at most {MAX_SIZE} mm")));
    }
    let spans = q.spans.unwrap_or([4, 4]);
    if spans.iter().any(|n| !(1..=MAX_SPANS).contains(n)) {
        return Err(bad(cmd, format!("`spans` must be two whole numbers from 1 to {MAX_SPANS}")));
    }
    let degree = q.degree.unwrap_or(3);
    if !DEGREES.contains(&degree) {
        return Err(bad(cmd, "`degree` must be 1 or 3"));
    }
    let sides = q.sides.unwrap_or(4);
    if !SIDES.contains(&sides) {
        return Err(bad(cmd, format!("`sides` must be a whole number from {} to {}", SIDES.start(), SIDES.end())));
    }
    let plane = match p.get("plane") {
        None | Some(Value::Null) => PlaneRef::Origin { name: "XY".into() },
        Some(v) => plane_param(s, Some(v), cmd)?,
    };
    let st = s.model.state();
    // An explicit plane (a picked face's) is in world coordinates already; an origin or
    // construction plane is the active component's, placed where that component is shown.
    let frame = if matches!(plane, PlaneRef::Custom { .. }) { 0 } else { s.active_component };
    let pl = solidcraft_doc::occurrence_mirror::world_plane(&s.doc, Some(&st), &plane, frame).map_err(|e| bad(cmd, e.to_string()))?;
    // The grid's corner on the plane: its origin, or half the size back along x and y.
    let corner = if q.centred.unwrap_or(true) { pl.to_world(Vec2::new(-q.size[0] / 2.0, -q.size[1] / 2.0)) } else { pl.origin };
    let placement = Placement { origin: corner, axes: [pl.x, pl.y, pl.normal()] };
    // A polygon is placed in the same box as a rectangle of its size (`Definition::polygon`).
    let definition =
        if sides == 4 { Definition::flat(placement, q.size, spans, degree) } else { Definition::polygon(placement, sides, q.size, spans[0], degree) }
            .map_err(|e| bad(cmd, e.to_string()))?;
    add_feature(s, p, FeatureKind::SurfaceTspline { definition: Box::new(definition), attached: Vec::new(), sewn: None, start: None })
}

/// A fill's or replacement's saved start and its sewing, as the edits read them.
#[derive(Clone)]
struct Fill {
    start: Start,
    sewn: Option<Sewn>,
}

impl Fill {
    /// The sewing a query or an edit's check builds with: none for a fill (its cage, locked and free
    /// points do not depend on Join, and a build without it does no split, sewing or solid proof);
    /// a replacement's own, which names its face and is always sewn.
    fn query_sewn(&self) -> Option<&Sewn> {
        match self.start.kind {
            StartKind::Fill => None,
            StartKind::Replace => self.sewn.as_ref(),
        }
    }
}

/// A T-spline Surface feature as the edits read it.
struct Found {
    id: u64,
    name: String,
    /// The component that holds it.
    component: u64,
    definition: Definition,
    /// Its attached sides, each named by its run (`Definition::read_by_run`).
    attached: Vec<Attachment>,
    /// Where that component is placed in the world: from the feature's frame into the world.
    frame: solidcraft_doc::Mat,
    /// From the world into the feature's frame.
    to_frame: solidcraft_doc::Mat,
    /// A fill's start and sewing; `None` for a sheet that did not start as a fill.
    fill: Option<Fill>,
}

/// The T-spline Surface `p` names.
fn tspline_feature(s: &Session, p: &Value, cmd: &str) -> Result<Found> {
    let id = super::edit::feature_id(s, p.get("feature"), cmd)?;
    tspline_in_world(s, id, cmd)
}

/// Feature `id`'s T-spline and attachments, and where the component that holds it is placed in
/// the world.
fn tspline_in_world(s: &Session, id: u64, cmd: &str) -> Result<Found> {
    let f = s.doc.feature(id).ok_or_else(|| bad(cmd, "`feature`: no such feature"))?;
    let FeatureKind::SurfaceTspline { definition, attached, sewn, start } = &f.kind else {
        return Err(bad(cmd, format!("`feature`: {} is not a T-spline Surface", f.name)));
    };
    let frame = if f.component == s.active_component {
        s.active_component_frame()
    } else {
        s.occurrence_placement(&s.doc.first_path(f.component)).map_or(solidcraft_doc::IDENTITY, |o| o.world)
    };
    let to_frame = solidcraft_doc::mat_inverse(&frame).ok_or_else(|| bad(cmd, "the feature's component is placed by a transform with no inverse"))?;
    // Each side read by its run's name, as attach saves it, so one saved under another name of its
    // run (a file written by hand, `timeline.edit`) is found by either, and the net lists it so.
    let attached = definition.read_by_run(attached);
    let fill = start.clone().map(|start| Fill { start, sewn: sewn.clone() });
    Ok(Found { id, name: f.name.clone(), component: f.component, definition: (**definition).clone(), attached, frame, to_frame, fill })
}

/// Refuse `why` for a fill: an edit a fill does not take (yet).
fn not_for_fill(f: &Found, cmd: &str, why: &str) -> Result<()> {
    if f.fill.is_some() { Err(bad(cmd, why)) } else { Ok(()) }
}

/// The cage of fill `fill` of feature `f` with its cage `definition`, built once in the model just
/// before it: the start the rim gives now, each free point moved by its offset, the locked points
/// fitted. The cage, its locked and its free points do not depend on Join, so it is built with
/// Join off: no split of the rim, no sewing and no solid proof for a query or an edit's check (the
/// timeline's rebuild sews it).
fn build_fill(s: &mut Session, cmd: &str, f: &Found, definition: &Definition, fill: &Fill) -> Result<TFilled<solidcraft_kernel::Body>> {
    s.flush_deferred_edits();
    let st = s.model.state_before(f.id);
    ts::build_fill(&s.doc, &st, f.component, &f.name, definition, &fill.start, fill.query_sewn()).map_err(|e| bad(cmd, e.to_string()))
}

/// Write a fill's `definition` and `start` into feature `f` through `timeline.edit`, and its
/// sewing when `sewn` is given (`Some(None)` takes it out), and say what it is now, with what the
/// edit did besides (`besides`).
fn write_fill(
    s: &mut Session,
    cmd: &str,
    f: &Found,
    definition: &Definition,
    start: &Start,
    sewn: Option<Option<&Sewn>>,
    besides: &Besides,
) -> Result<Value> {
    let saved = s.doc.feature(f.id).map(|x| solidcraft_doc::json_layout::to_value(&x.kind)).transpose().map_err(|e| bad(cmd, e.to_string()))?;
    let was = |key: &str| saved.as_ref().and_then(|k| k.get(key));
    let mut set = serde_json::Map::new();
    set.insert(
        "definition".into(),
        whole(solidcraft_doc::json_layout::to_value(definition).map_err(|e| bad(cmd, e.to_string()))?, was("definition")),
    );
    set.insert("start".into(), whole(solidcraft_doc::json_layout::to_value(start).map_err(|e| bad(cmd, e.to_string()))?, was("start")));
    if let Some(sewn) = sewn {
        set.insert("sewn".into(), solidcraft_doc::json_layout::to_value(sewn).map_err(|e| bad(cmd, e.to_string()))?);
    }
    let edit = super::find_command("timeline.edit").ok_or_else(|| bad(cmd, "timeline.edit"))?;
    (edit.run)(s, &json!({"feature": f.id, "set": Value::Object(set)}))?;
    reply(cmd, f, definition, besides)
}

/// Write `edited`, the cage of fill `fill` after an edit of its grid (a split, a merge, a weight
/// change), into feature `f`, rebased: closed under its sides' rule, its absolute
/// points kept and its offsets taken from the start on the new grid, so the shape does not move.
/// It is saved as fitted, as an attached cage is: the rim rows the edit added are fitted to the rim
/// (the free points and their offsets are the rebase's). `besides` is what the edit did besides;
/// the rule's closure is added to it.
fn write_rebased(s: &mut Session, cmd: &str, f: &Found, fill: &Fill, edited: Definition, besides: Besides) -> Result<Value> {
    let Rebased { definition, start, besides, .. } = rebased(s, cmd, f, fill, &edited, true, besides)?;
    write_fill(s, cmd, f, &definition, &start, None, &besides)
}

/// A fill rebased and built once ([`rebased`]).
struct Rebased {
    definition: Definition,
    start: Start,
    made: TFilled<solidcraft_kernel::Body>,
    besides: Besides,
}

/// `edited` rebased for `fill`, whose start names the orders to meet its edges at, and built, its
/// cage as fitted ([`write_rebased`]). With `keep` off the free points take the start itself, on the
/// same grid, in place of keeping their places.
fn rebased(s: &mut Session, cmd: &str, f: &Found, fill: &Fill, edited: &Definition, keep: bool, mut besides: Besides) -> Result<Rebased> {
    s.flush_deferred_edits();
    let st = s.model.state_before(f.id);
    let (definition, mut start, answer) =
        ts::rebase_fill(&s.doc, &st, f.component, &f.name, edited, &fill.start, fill.sewn.as_ref()).map_err(|e| bad(cmd, e.to_string()))?;
    if !keep {
        start.offsets.fill(Vec3::ZERO);
    }
    let made = build_fill(s, cmd, f, &definition, &Fill { start: start.clone(), sewn: fill.sewn.clone() })?;
    let definition = definition.fitted(made.cage.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    besides.closed.extend(answer.closed.iter().copied());
    besides.round_star.extend(answer.round_star.iter().copied());
    Ok(Rebased { definition, start, made, besides })
}

/// `surface.tspline.edge_order` on a fill or a replacement: the edge at `edge`, every edge along
/// `side`, or with neither all of them, met at `order`. The cage as built is rebased for the new
/// orders on its own layout: a shaped one keeps every free point where it is, one the
/// new orders hold is fitted to the edges (the reply counts those the user had placed); an unshaped
/// one takes the new orders' start, as a fill made at them does. A change that changes nothing
/// writes nothing.
fn write_reordered(s: &mut Session, cmd: &str, f: &Found, fill: &Fill, q: &EdgeOrderParams, p: &Value) -> Result<Value> {
    let order = if q.order.trim() == AS_FACE {
        if fill.start.kind == StartKind::Fill {
            return Err(bad(cmd, "An opening has no old face to follow. Tip: choose Touch (g0), Tangent (g1) or Curvature (g2)."));
        }
        None
    } else {
        Some(crate::params::continuity(cmd, p.get("order"), "`order`", Construction::TsplineAttach)?)
    };
    if f.definition.degree.contains(&1) && order != Some(Continuity::G0) {
        return Err(bad(cmd, LINEAR_FILL));
    }
    let side = q.side.as_deref().map(|v| side_param(v, cmd)).transpose()?;
    if q.chart.is_some() && side.is_none() {
        return Err(bad(cmd, "`chart` goes with `side`: give both, or neither for every edge"));
    }
    let made = build_fill(s, cmd, f, &f.definition, fill)?;
    let mut besides = Besides::default();
    let edges: Option<Vec<Vec3>> = match (&q.edge, side) {
        (Some(edge), _) => {
            let at = solidcraft_doc::apply_point(&f.to_frame, edge.0);
            if !at.is_finite() {
                return Err(bad(cmd, "`edge` must be a finite point"));
            }
            Some(vec![at])
        }
        (None, Some(side)) => {
            let part = (q.chart.unwrap_or(0), side.kernel());
            let along = made.layout.sides.iter().find(|x| x.parts.contains(&part)).ok_or_else(|| {
                bad(
                    cmd,
                    format!("{} meets no edge: it lies inside the sheet. Tip: use a side the net lists in `sides`.", ts::side_name(part.0, side)),
                )
            })?;
            besides = besides.on(along.chart, Side::from_kernel(along.side));
            Some(along.edges.iter().map(|(at, _)| *at).collect())
        }
        (None, None) => None,
    };
    let st = s.model.state_before(f.id);
    let start = ts::with_fill_order(&s.doc, &st, f.component, &fill.start, fill.sewn.as_ref(), edges.as_deref(), order)
        .map_err(|e| bad(cmd, e.to_string()))?;
    besides.refitted = Some(0);
    if start == fill.start {
        return reply(cmd, f, &f.definition, &besides);
    }
    let current = f.definition.fitted(made.cage.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let next = Fill { start, sewn: fill.sewn.clone() };
    // Shaping made for the old orders may cross the new ones, which only the build shows, some of it
    // in the timeline's rebuild, where a fill is sewn: a refusal with no way out of its own gets one.
    let unsuited = |e: crate::EngineError| {
        let e = match e {
            crate::EngineError::BadParams { msg, .. } => msg,
            e => e.to_string(),
        };
        if e.contains("Tip: ") {
            return bad(cmd, e);
        }
        bad(
            cmd,
            format!(
                "{}. Tip: these edges don't take this continuity with the surface as it is shaped now: move the points beside them back towards their neighbours, or choose another.",
                e.trim_end_matches('.')
            ),
        )
    };
    let mut done = rebased(s, cmd, f, &next, &current, ts::is_shaped(&fill.start), besides).map_err(unsuited)?;
    // Sides that between them hold every point leave nothing to carry the sheet from one to the
    // other: it can swing far off the opening (a four-cornered one of 2 spans at Curvature did).
    if made.free.contains(&true) && !done.made.free.contains(&true) {
        return Err(bad(cmd, NO_ROOM));
    }
    done.besides.refitted = Some(ts::refitted(&made, &done.made));
    write_fill(s, cmd, f, &done.definition, &done.start, None, &done.besides).map_err(unsuited)
}

/// `new`, a field as it is to be saved, with every key it leaves out that `old`, the saved one, has
/// set empty: `timeline.edit` merges objects, so a key a definition or a start no longer writes (the
/// edges' own orders, the marks, the further charts) would otherwise stay as it was.
pub fn whole(new: Value, old: Option<&Value>) -> Value {
    let (Value::Object(mut new), Some(Value::Object(old))) = (new.clone(), old) else { return new };
    for (key, was) in old {
        let now = match (new.remove(key), was) {
            (Some(now), _) => whole(now, Some(was)),
            (None, Value::Array(_)) => json!([]),
            (None, _) => Value::Null,
        };
        new.insert(key.clone(), now);
    }
    Value::Object(new)
}

/// The side `v` names.
fn side_param(v: &str, cmd: &str) -> Result<Side> {
    Side::parse(v).ok_or_else(|| bad(cmd, "`side` must be s0, s1, t0 or t1"))
}

/// The side of the sheet that `side` of chart `chart` (default 0) lies on, named as an attachment
/// is saved: by its run's lowest chart and that chart's side (`Definition::sheet_run`). On a cage
/// of one chart, chart 0's side is its own, as before charts; any other chart, a joined side and a
/// loop round a ring are the kernel's to refuse.
fn chart_param(f: &Found, chart: Option<usize>, side: Side, cmd: &str) -> Result<(usize, Side)> {
    let chart = chart.unwrap_or(0);
    if chart == 0 && f.definition.charts.is_empty() && f.definition.joins.is_empty() {
        return Ok((0, side));
    }
    f.definition.sheet_run(chart, side).map_err(|e| bad(cmd, e.to_string()))
}

/// The lines the closure to analysis-suitability added, as the reply lists them.
fn closed_lines(lines: &[TAddedLine]) -> Vec<TsplineClosedLine> {
    lines
        .iter()
        .map(|l| TsplineClosedLine {
            chart: l.chart,
            along: match l.along {
                TDir::S => "s",
                TDir::T => "t",
            }
            .into(),
            at: l.at,
            range: l.range,
        })
        .collect()
}

/// The sheet of `f` with its sides tied by `attached`, built once in the model just before it.
fn build(s: &mut Session, cmd: &str, f: &Found, definition: &Definition, attached: &[Attachment]) -> Result<TAttached<solidcraft_kernel::Body>> {
    // The chains are read from the model as it is, with every edit before this one.
    s.flush_deferred_edits();
    let st = s.model.state_before(f.id);
    ts::build_attached(&s.doc, &st, f.component, definition, attached).map_err(|e| bad(cmd, e.to_string()))
}

/// `attached` with the names it lacks given (`ts::named`): the persistent names of the chains'
/// edges and of the pins' edges and faces, read from the model just before `f`, by which every
/// rebuild finds them again.
fn named(s: &mut Session, cmd: &str, f: &Found, attached: &[Attachment]) -> Result<Vec<Attachment>> {
    s.flush_deferred_edits();
    let st = s.model.state_before(f.id);
    ts::named(&s.doc, &st, f.component, attached).map_err(|e| bad(cmd, e.to_string()))
}

/// The cage of `f` as the sheet shown is built: with a side attached, fitted again to the chains as
/// they are now (a rebuild fits the locked rows and saves nothing, so the saved cage keeps only the
/// last edit's fit); else as saved.
fn current_cage(s: &mut Session, cmd: &str, f: &Found) -> Result<Definition> {
    current_cage_locks(s, cmd, f).map(|(cage, _)| cage)
}

/// Whether `attached` gives an edge its own order: the points it locks are then the build's, per
/// piece of the chain (an edge at Touch beside one at Tangent locks fewer rows), not the sides'
/// rows at their highest order, which would refuse points the net shows free.
fn per_edge(attached: &[Attachment]) -> bool {
    attached.iter().any(|a| !a.edge_orders.is_empty())
}

/// Whether a side of `attached` takes a thin band at Curvature: its first inner row is then free
/// (the tangent handle), which the sides' rows (`Definition::locked`) would lock, so only a build
/// says which points are locked.
fn thin_at_g2(attached: &[Attachment]) -> bool {
    attached.iter().any(|a| a.top_order() == Continuity::G2 && matches!(a.band, Some(ts::Band::Thin(_))))
}

/// [`current_cage`], with the points that build locks where an edge has its own order ([`per_edge`]);
/// `None` otherwise, where `Definition::locked` says the same from the sides' rows.
fn current_cage_locks(s: &mut Session, cmd: &str, f: &Found) -> Result<(Definition, Option<Vec<bool>>)> {
    if let Some(fill) = &f.fill {
        // A fill's cage as built, its rim rows fitted to the rim, with the points the rim locks.
        let made = build_fill(s, cmd, f, &f.definition, fill)?;
        let locked = fill_held(&made);
        let cage = f.definition.fitted(made.cage).map_err(|e| bad(cmd, e.to_string()))?;
        if locked.len() != cage.points.len() {
            return Err(bad(cmd, "the fill's locked points do not match its cage"));
        }
        return Ok((cage, Some(locked)));
    }
    if f.attached.is_empty() {
        return Ok((f.definition.clone(), None));
    }
    let made = build(s, cmd, f, &f.definition, &f.attached)?;
    // The build's own locks: per piece of a chain where an edge has its own order, and a thin
    // side's first inner row free at G2 (its tangent handle), which the sides' rows would lock.
    let locked = Some(made.locked.clone());
    let cage = f.definition.fitted(made.cage).map_err(|e| bad(cmd, e.to_string()))?;
    // A mask of another length would leave every point free: refused, as `shown` refuses it.
    if locked.as_ref().is_some_and(|l| l.len() != cage.points.len()) {
        return Err(bad(cmd, "the attached sheet's locked points do not match its cage"));
    }
    Ok((cage, locked))
}

/// Feature `id`'s control net in world coordinates (the T-spline Surface editor draws it).
pub fn net(s: &Session, id: u64) -> Result<TsplineNet> {
    let cmd = "surface.tspline.net";
    let f = tspline_in_world(s, id, cmd)?;
    let frame = f.frame;
    let world = |p: Vec3| -> [f64; 3] {
        let w = solidcraft_doc::apply_point(&frame, p);
        [w.x, w.y, w.z]
    };
    let towards = |v: Vec3| -> [f64; 3] {
        let w = solidcraft_doc::apply_vector(&frame, v);
        [w.x, w.y, w.z]
    };
    let before = s.model.state_before(id);
    let (definition, locked, flips, seams, fill_layout) = shown(s, &f);
    let definition = &definition;
    let (fill_layout, fill_sides) = fill_layout.map_or((None, Vec::new()), |(layout, sides)| (Some(layout), sides));
    // The lines, squares, frame points, star points and sides from one build of the cage.
    let net = definition.net().map_err(|e| bad(cmd, e.to_string()))?;
    Ok(TsplineNet {
        feature: id,
        degree: definition.degree,
        points: definition.placed_points().into_iter().map(world).collect(),
        frame: net.frame.iter().enumerate().filter(|(_, h)| **h).map(|(k, _)| k).collect(),
        lines: net.lines,
        squares: net
            .squares
            .into_iter()
            .map(|q| TsplineSquare { at: q.at, point: world(q.point), outline: q.outline, chart: q.chart, star: q.star })
            .collect(),
        stars: net.stars.into_iter().map(|q| TsplineStar { point: q.point, valence: q.valence }).collect(),
        sides: net
            .sides
            .into_iter()
            .map(|q| TsplineSide {
                chart: q.chart,
                side: Side::from_kernel(q.side).as_str().into(),
                // A fill names each of its sides, one closed round its rim among them.
                run: fill_sides
                    .iter()
                    .find(|x| x.parts.contains(&(q.chart, q.side)))
                    .map(|x| (x.chart, x.side))
                    .or(q.run)
                    .map(|(chart, side)| sheet_side(chart, Side::from_kernel(side))),
                points: q.points,
            })
            .collect(),
        locked,
        weights: definition.weights.clone(),
        attached: f
            .attached
            .iter()
            .map(|a| TsplineAttached {
                chart: a.chart,
                side: a.side.as_str().into(),
                order: a.order.as_str().into(),
                to: if a.body().is_some() { "edges" } else { "curves" }.into(),
            })
            .chain(fill_sides.iter().map(|x| TsplineAttached {
                chart: x.chart,
                side: Side::from_kernel(x.side).as_str().into(),
                order: x.order.as_str().into(),
                to: "edges".into(),
            }))
            .collect(),
        flips: flips
            .into_iter()
            .map(|q| {
                let [continued, other] = q.faces;
                TsplineFlip {
                    chart: q.chart,
                    side: Side::from_kernel(q.side).as_str().into(),
                    at: world(q.at),
                    into: towards(q.into),
                    faces: [world(continued), world(other)],
                    pinned: q.pinned,
                }
            })
            .collect(),
        chain_edges: ts::chain_edges(&s.doc, &before, f.component, &f.attached)
            .into_iter()
            .map(|e| TsplineChainEdge { chart: e.chart, side: e.side.as_str().into(), at: world(e.at), order: e.order.as_str().into(), own: e.own })
            .chain(fill_chain_edges(s, &before, &f, &fill_sides))
            .collect(),
        // The bodies and sketches the sheet is built among: a side attaches to these and no others.
        attachable: before.bodies.iter().filter(|b| !b.body.is_mesh()).map(|b| b.name.clone()).collect(),
        attachable_sketches: before.sketches.iter().map(|k| k.feature).collect(),
        bands: f
            .attached
            .iter()
            .filter(|a| a.top_order() > Continuity::G0)
            .map(|a| {
                // The band as built (the seam names its side by the run, as the attachment does).
                let built = seams.iter().find(|m| m.chart == a.chart && Side::from_kernel(m.side) == a.side).and_then(|m| m.band.as_ref());
                TsplineBand {
                    chart: a.chart,
                    side: a.side.as_str().into(),
                    fraction: match a.band {
                        Some(ts::Band::Thin(f)) => Some(f),
                        Some(ts::Band::Spread(_)) | None => None,
                    },
                    width_mm: built.map(|b| b.width),
                    radius_mm: built.and_then(|b| b.radius),
                    inner: built.map(|b| b.inner.iter().map(|p| world(*p)).collect()).unwrap_or_default(),
                }
            })
            .collect(),
        fill_layout,
        fill_continuity: f.fill.as_ref().map(|x| TsplineFillContinuity {
            of: match x.start.kind {
                StartKind::Fill => "opening",
                StartKind::Replace => "face",
            }
            .into(),
            order: x.start.rim.as_ref().map(|r| r.order).or(x.start.order).map_or(AS_FACE, Continuity::as_str).into(),
        }),
        fill_marks: f
            .fill
            .iter()
            .filter_map(|x| x.start.rim.as_ref())
            .flat_map(|rim| rim.corners.iter())
            .map(|c| TsplineFillMark {
                at: world(c.at.0),
                class: match c.class {
                    MarkClass::Corner => "corner",
                    MarkClass::Straight => "straight",
                }
                .into(),
            })
            .collect(),
        fill_rim: f
            .fill
            .iter()
            .filter_map(|x| x.start.rim.as_ref())
            .flat_map(|rim| rim_polylines(s, &before, &f, rim))
            .map(|line| line.into_iter().map(world).collect())
            .collect(),
    })
}

/// The edges a fill's or replacement's sides `sides` meet, as the net lists an attached side's: each
/// once a side (not once per piece where a mark cuts it) with the order it is met at and whether it
/// is its own.
fn fill_chain_edges(s: &Session, before: &solidcraft_doc::ModelState, f: &Found, sides: &[TFillSide]) -> Vec<TsplineChainEdge> {
    let Some(fill) = &f.fill else { return Vec::new() };
    let edges: Vec<(&TFillSide, Vec3, Continuity)> = sides.iter().flat_map(|x| x.edges.iter().map(move |(at, order)| (x, *at, *order))).collect();
    let points: Vec<Vec3> = edges.iter().map(|(_, at, _)| *at).collect();
    let own = ts::own_orders(&s.doc, before, f.component, &fill.start, fill.sewn.as_ref(), &points);
    let mut seen: Vec<(usize, Side, usize)> = Vec::with_capacity(edges.len());
    edges
        .into_iter()
        .zip(own)
        .filter(|((x, ..), (edge, _))| {
            let Some(edge) = *edge else { return true };
            let key = (x.chart, Side::from_kernel(x.side), edge);
            let new = !seen.contains(&key);
            if new {
                seen.push(key);
            }
            new
        })
        .map(|((x, at, order), (_, own))| {
            let w = solidcraft_doc::apply_point(&f.frame, at);
            TsplineChainEdge {
                chart: x.chart,
                side: Side::from_kernel(x.side).as_str().into(),
                at: [w.x, w.y, w.z],
                order: order.as_str().into(),
                own,
            }
        })
        .collect()
}

/// How far a rim edge's sample may stand off the edge between its points (mm): fine enough that
/// a marker dragged along it stays on the edge as drawn.
const RIM_SAG: f64 = 0.01;

/// A fill's rim edges in the model before it (`before`), each found by its name as a rebuild finds
/// it (each edge once), as points on its exact curve in the feature's frame: where the editor puts
/// and drags marks. An edge no longer found, or not read, is left out; the build says why.
fn rim_polylines(s: &Session, before: &solidcraft_doc::ModelState, f: &Found, rim: &Rim) -> Vec<Vec<Vec3>> {
    let Ok(shown) = solidcraft_doc::state_in_frame(&s.doc, before, f.component) else { return Vec::new() };
    let Some(b) = shown.body(&rim.body) else { return Vec::new() };
    let mut found: Vec<usize> = Vec::with_capacity(rim.edges.len());
    for (p, name) in rim.edges.iter().zip(&rim.edge_names) {
        if let Ok(hit) = solidcraft_doc::naming::locate_edge(b, name, p.0)
            && !found.contains(&hit.edge)
        {
            found.push(hit.edge);
        }
    }
    let q = solidcraft_kernel::query::Query::of(&b.body);
    found.into_iter().filter_map(|e| q.edge_points(e, RIM_SAG)).map(|points| points.into_iter().map(|(_, p)| p).collect()).collect()
}

/// The cage of `f` as the sheet shown is built, from the model just before it, with its locked
/// points and its flip widgets: with a side attached, fitted to the chains as they are now (a
/// rebuild fits the locked rows, and the saved cage keeps only the last edit's fit, so a chain that
/// moved since leaves it behind). A saved attachment the kernel refuses still gives the saved cage:
/// no point locked, no widget.
fn shown(s: &Session, f: &Found) -> (Definition, Vec<bool>, Vec<TFlip>, Vec<TSeam>, Option<(TsplineFillLayout, Vec<TFillSide>)>) {
    if let Some(fill) = &f.fill {
        // A fill as built, its rim rows fitted and locked (with Join off: the cage does not depend
        // on it, and the net is read on the window thread); it has no flip widgets.
        let before = s.model.state_before(f.id);
        let built = ts::build_fill(&s.doc, &before, f.component, &f.name, &f.definition, &fill.start, fill.query_sewn()).ok().and_then(|made| {
            let locked = fill_held(&made);
            let layout = (layout_reply(&made, &f.frame), made.layout.sides.clone());
            let fitted = f.definition.fitted(made.cage).ok()?;
            (locked.len() == fitted.points.len()).then_some((fitted, locked, Vec::new(), Vec::new(), Some(layout)))
        });
        return built.unwrap_or_else(|| (f.definition.clone(), vec![false; f.definition.points.len()], Vec::new(), Vec::new(), None));
    }
    let built = if f.attached.is_empty() {
        None
    } else {
        let before = s.model.state_before(f.id);
        ts::build_attached(&s.doc, &before, f.component, &f.definition, &f.attached).ok().and_then(|made| {
            let TAttached { cage, locked, flips, seams, .. } = made;
            let fitted = f.definition.fitted(cage).ok()?;
            (locked.len() == fitted.points.len()).then_some((fitted, locked, flips, seams, None))
        })
    };
    built.unwrap_or_else(|| (f.definition.clone(), vec![false; f.definition.points.len()], Vec::new(), Vec::new(), None))
}

/// `surface.tspline.net`: the control net, as `net` gives it.
fn read_net(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.tspline.net";
    let id = super::edit::feature_id(s, p.get("feature"), cmd)?;
    solidcraft_doc::json_layout::to_value(net(s, id)?).map_err(|e| bad(cmd, e.to_string()))
}

/// A side of the sheet as a reply names it: `{chart, side}`.
fn sheet_side(chart: usize, side: Side) -> TsplineSheetSide {
    TsplineSheetSide { chart, side: side.as_str().into() }
}

/// What an edit did besides what it was asked, for its reply: the lines added to close the cage
/// to analysis-suitability and the star points whose rings were split; and the side attach, detach
/// or continue named, as saved.
#[derive(Default)]
struct Besides {
    closed: Vec<TAddedLine>,
    round_star: Vec<usize>,
    side: Option<(usize, Side)>,
    /// How many points the user had placed a change of a fill's orders could not keep in place.
    refitted: Option<usize>,
}

impl Besides {
    /// What `edits` did, in order: a split's own, then the attachment rule's after it.
    fn of(edits: &[&Edited]) -> Besides {
        Besides {
            closed: edits.iter().flat_map(|e| e.closed.iter().copied()).collect(),
            round_star: edits.iter().flat_map(|e| e.round_star.iter().copied()).collect(),
            side: None,
            refitted: None,
        }
    }

    /// These, with the side the edit named.
    fn on(self, chart: usize, side: Side) -> Besides {
        Besides { side: Some((chart, side)), ..self }
    }
}

/// Write `definition` into feature `f` through `timeline.edit`, with `attached` when the edit
/// changes the attachments, and say what it is now, with what the edit did besides (`besides`).
fn write(s: &mut Session, cmd: &str, f: &Found, definition: &Definition, attached: Option<&[Attachment]>, besides: &Besides) -> Result<Value> {
    let mut set = serde_json::Map::new();
    set.insert("definition".into(), solidcraft_doc::json_layout::to_value(definition).map_err(|e| bad(cmd, e.to_string()))?);
    if let Some(attached) = attached {
        set.insert("attached".into(), solidcraft_doc::json_layout::to_value(attached).map_err(|e| bad(cmd, e.to_string()))?);
    }
    let edit = super::find_command("timeline.edit").ok_or_else(|| bad(cmd, "timeline.edit"))?;
    (edit.run)(s, &json!({"feature": f.id, "set": Value::Object(set)}))?;
    reply(cmd, f, definition, besides)
}

/// What an edit of feature `f` to `definition` says it is now, with what it did besides.
fn reply(cmd: &str, f: &Found, definition: &Definition, besides: &Besides) -> Result<Value> {
    let reply = TsplineEdited {
        feature: f.id,
        edited: f.name.clone(),
        points: definition.points.len(),
        lines: [definition.s.len(), definition.t.len()],
        closed: closed_lines(&besides.closed),
        round_star: besides.round_star.clone(),
        side: besides.side.map(|(chart, side)| sheet_side(chart, side)),
        refitted: besides.refitted,
    };
    solidcraft_doc::json_layout::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

/// Write `definition` and `attached` into feature `f`: with a side attached, the cage as the
/// kernel fits it to the chains (the saved cage keeps the last fit). `attached` is
/// written when `changed`; `besides` is what the edit did besides, for the reply.
fn write_fitted(
    s: &mut Session,
    cmd: &str,
    f: &Found,
    definition: Definition,
    attached: &[Attachment],
    changed: bool,
    besides: &Besides,
) -> Result<Value> {
    let definition = if attached.is_empty() {
        definition
    } else {
        let made = build(s, cmd, f, &definition, attached)?;
        definition.fitted(made.cage).map_err(|e| bad(cmd, e.to_string()))?
    };
    write(s, cmd, f, &definition, changed.then_some(attached), besides)
}

/// `surface.tspline.move_points`: move the picked control points by one vector, or each to a point.
fn move_points(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.tspline.move_points";
    let q: MovePointsParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let f = tspline_feature(s, p, cmd)?;
    if q.points.is_empty() || q.points.len() > MAX_POINTS {
        return Err(bad(cmd, format!("`points` must pick 1 to {MAX_POINTS} control points")));
    }
    if let Some(fill) = f.fill.clone() {
        return move_fill_points(s, cmd, &f, &fill, &q);
    }
    // The picks take the points the net shows: the cage as the sheet is built now.
    let (current, built_locks) = current_cage_locks(s, cmd, &f)?;
    let (definition, to_frame) = (&current, f.to_frame);
    let placed = definition.placed_points();
    let picked = picks(definition, &to_frame, &q.points, cmd)?;
    if !f.attached.is_empty() {
        let locked = match built_locks {
            Some(locked) => locked,
            None => definition.locked(&f.attached).map_err(|e| bad(cmd, e.to_string()))?,
        };
        if picked.iter().any(|&k| locked.get(k).copied().unwrap_or(false)) {
            return Err(bad(cmd, LOCKED));
        }
    }
    let moves = moves_of(&q, &picked, &placed, &to_frame, cmd)?;
    let moved = definition.moved(&moves).map_err(|e| bad(cmd, e.to_string()))?;
    let attached = f.attached.clone();
    write_fitted(s, cmd, &f, moved, &attached, false, &Besides::default())
}

/// The moves `q` asks of the picked control points `picked` (indices into `placed`, the cage's
/// points in the feature's frame): one vector for every point (`by`), or each to a world point
/// (`to`), in the feature's frame.
fn moves_of(q: &MovePointsParams, picked: &[usize], placed: &[Vec3], to_frame: &solidcraft_doc::Mat, cmd: &str) -> Result<Vec<(usize, Vec3)>> {
    match (&q.by, &q.to) {
        (Some(by), None) => {
            let v = solidcraft_doc::apply_vector(to_frame, by.0);
            Ok(picked.iter().map(|&k| (k, v)).collect())
        }
        (None, Some(to)) => {
            if to.len() != picked.len() {
                return Err(bad(cmd, "`to` must give one point for each pick in `points`"));
            }
            let mut out = Vec::with_capacity(to.len());
            for (&k, target) in picked.iter().zip(to) {
                let from = placed.get(k).copied().ok_or_else(|| bad(cmd, "a picked control point is missing"))?;
                out.push((k, solidcraft_doc::apply_point(to_frame, target.0) - from));
            }
            Ok(out)
        }
        _ => Err(bad(cmd, "give `by` (one move for every point) or `to` (a point for each), not both")),
    }
}

/// Whether each point of a fill's or replacement's cage as built (`made`) is held, not the user's
/// to move: locked by the attachment to its edges, or not free in its start (a frame row that
/// follows its edge row, a kink's inner point held on its bisector, a hidden frame point), so it
/// has no offset to change. The one rule the net's `locked` (what the canvas draws held) and the
/// move's refusal share, so a point drawn free always moves.
fn fill_held(made: &TFilled<solidcraft_kernel::Body>) -> Vec<bool> {
    (0..made.cage.points.len()).map(|k| made.locked.get(k).copied().unwrap_or(true) || !made.free.get(k).copied().unwrap_or(false)).collect()
}

/// `surface.tspline.move_points` on a fill: the picks take the cage as built, a point
/// the rim locks is refused, and each moved free point's offset from the start changes by its
/// move, saved with the cage. The rebuild then puts each free point at the start plus its offset.
fn move_fill_points(s: &mut Session, cmd: &str, f: &Found, fill: &Fill, q: &MovePointsParams) -> Result<Value> {
    let made = build_fill(s, cmd, f, &f.definition, fill)?;
    let current = f.definition.fitted(made.cage.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let placed = current.placed_points();
    let picked = picks(&current, &f.to_frame, &q.points, cmd)?;
    let held = fill_held(&made);
    if picked.iter().any(|&k| held.get(k).copied().unwrap_or(true)) {
        return Err(bad(cmd, LOCKED_FILL));
    }
    let moves = moves_of(q, &picked, &placed, &f.to_frame, cmd)?;
    let moved = current.moved(&moves).map_err(|e| bad(cmd, e.to_string()))?;
    let offsets = ts::fill_offsets(&current, &fill.start.offsets, &made, &moves).map_err(|e| bad(cmd, e.to_string()))?;
    let start = Start { offsets, ..fill.start.clone() };
    write_fill(s, cmd, f, &moved, &start, None, &Besides::default())
}

/// The control points of `definition` (the cage as the sheet shown is built) that the world
/// points `points` pick, each the nearest one that is not a frame point; two picks of one point are
/// refused.
fn picks(definition: &Definition, to_frame: &solidcraft_doc::Mat, points: &[Point3], cmd: &str) -> Result<Vec<usize>> {
    let mut picked: Vec<usize> = Vec::with_capacity(points.len());
    for at in points {
        let k =
            definition.nearest_point(solidcraft_doc::apply_point(to_frame, at.0)).ok_or_else(|| bad(cmd, "the T-spline has no control points"))?;
        if picked.contains(&k) {
            return Err(bad(cmd, format!("two picks reach the same control point (number {k}): pick each point once")));
        }
        picked.push(k);
    }
    Ok(picked)
}

/// What a weight change or range of a locked point is told.
const LOCKED_WEIGHT: &str = "This point follows the attached side, so its weight is fixed. Tip: detach the side to change it.";

/// `surface.tspline.weight`: change the picked control points' weights by one factor, or each to a
/// value; each keeps its place, and the hidden frame points take their share.
fn weight(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.tspline.weight";
    let q: WeightParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let f = tspline_feature(s, p, cmd)?;
    if q.points.is_empty() || q.points.len() > MAX_POINTS {
        return Err(bad(cmd, format!("`points` must pick 1 to {MAX_POINTS} control points")));
    }
    let change = match (q.by, q.to.as_deref()) {
        (Some(by), None) => WeightChange::By(by),
        (None, Some(to)) => WeightChange::To(to),
        _ => return Err(bad(cmd, "give `by` (one factor for every point) or `to` (a weight for each), not both")),
    };
    // The picks take the points the net shows: the cage as the sheet is built now. The locked
    // points are refused by the definition, naming the side that locks them; where an edge has
    // its own order, only those the build locks, which the sides' rows would overstate.
    let (current, built_locks) = current_cage_locks(s, cmd, &f)?;
    let picked = picks(&current, &f.to_frame, &q.points, cmd)?;
    let weighted = current.weighted(&picked, change, &f.attached, built_locks.as_deref(), &f.frame).map_err(|e| bad(cmd, e.to_string()))?;
    if let Some(fill) = f.fill.clone() {
        return write_rebased(s, cmd, &f, &fill, weighted, Besides::default());
    }
    let attached = f.attached.clone();
    write_fitted(s, cmd, &f, weighted, &attached, false, &Besides::default())
}

/// The factors the weights of `definition`'s control points `picked` may be scaled by, a point
/// `attached` locks refused: by `built_locks` where given (an edge with its own order,
/// [`per_edge`]), else by the sides' rows. Where an edge has its own order and no build was made
/// (the editor's read on the window thread), the locks are not checked here: the editor offers
/// only the points the net shows free, and `surface.tspline.weight` checks them again.
fn range_of(
    definition: &Definition,
    attached: &[Attachment],
    built_locks: Option<&[bool]>,
    picked: &[usize],
    cmd: &str,
) -> Result<TsplineWeightRange> {
    let locked = match built_locks {
        Some(locked) => locked.to_vec(),
        None if attached.is_empty() || per_edge(attached) || thin_at_g2(attached) => Vec::new(),
        None => definition.locked(attached).map_err(|e| bad(cmd, e.to_string()))?,
    };
    if picked.iter().any(|&k| locked.get(k).copied().unwrap_or(false)) {
        return Err(bad(cmd, LOCKED_WEIGHT));
    }
    let r = definition.weight_range(picked).map_err(|e| bad(cmd, e.to_string()))?;
    Ok(TsplineWeightRange { min: r.min, max: r.max })
}

/// `surface.tspline.weight_range`: the factors the picked control points' weights may be scaled by.
fn read_weight_range(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.tspline.weight_range";
    let q: WeightRangeParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let f = tspline_feature(s, p, cmd)?;
    if q.points.is_empty() || q.points.len() > MAX_POINTS {
        return Err(bad(cmd, format!("`points` must pick 1 to {MAX_POINTS} control points")));
    }
    let (current, built_locks) = current_cage_locks(s, cmd, &f)?;
    let picked = picks(&current, &f.to_frame, &q.points, cmd)?;
    solidcraft_doc::json_layout::to_value(range_of(&current, &f.attached, built_locks.as_deref(), &picked, cmd)?).map_err(|e| bad(cmd, e.to_string()))
}

/// The factors the weights of feature `id`'s control points `picked` (indices into the net's
/// `points`) may be scaled by: what the editor's weight ring clamps its drag to, read as the drag
/// starts on the window thread. It reads the saved cage, without building the sheet: a fit to the
/// chains moves only locked points, and the range depends on the grid, the weights and the frame
/// shares alone, which the fit keeps (and attach saves the rule's grid), so the answer is the
/// shown cage's, at the cost of the cage's own checks.
pub fn weight_range(s: &Session, id: u64, picked: &[usize]) -> Result<TsplineWeightRange> {
    let cmd = "surface.tspline.weight_range";
    let f = tspline_in_world(s, id, cmd)?;
    if picked.is_empty() || picked.len() > MAX_POINTS {
        return Err(bad(cmd, format!("pick 1 to {MAX_POINTS} control points")));
    }
    range_of(&f.definition, &f.attached, None, picked, cmd)
}

/// The squares `picks` names, each `(chart, [s, t])`, checked, and the feature `p` names. A chart
/// the cage does not have is the kernel's to refuse.
fn squares(s: &Session, p: &Value, picks: Vec<SquarePick>, cmd: &str) -> Result<(Found, Vec<(usize, [f64; 2])>)> {
    let f = tspline_feature(s, p, cmd)?;
    let picked: Vec<(usize, [f64; 2])> = picks.into_iter().map(|q| q.chart_and_at()).collect();
    if picked.iter().flat_map(|(_, at)| at).any(|x| !x.is_finite()) {
        return Err(bad(cmd, "`squares` must be parameter points [s, t] of finite numbers"));
    }
    Ok((f, picked))
}

/// `surface.tspline.split`: split the grid squares that hold the given parameter points in four,
/// or with `cut` in two, along or across the row they make. With a side attached, the cage is
/// refined again where the side needs it.
fn split(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.tspline.split";
    let q: SplitParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let (f, picked) = squares(s, p, q.squares, cmd)?;
    // The split's own ring splits and closure, then the attachment rule's on its result. At most
    // one of the two reports anything: a split that splits a ring closes the cage after it, so the
    // rule finds it suitable already, and one that does not leaves no report of its own. So the
    // indices given are the saved cage's.
    let cage = current_cage(s, cmd, &f)?;
    let split = match q.cut.unwrap_or_default() {
        SplitCut::Both => cage.split_report(&picked),
        SplitCut::Lengthwise => cage.split_in_two(&picked, TRowCut::Lengthwise),
        SplitCut::Crosswise => cage.split_in_two(&picked, TRowCut::Crosswise),
    }
    .map_err(|e| bad(cmd, e.to_string()))?;
    // A fill's sides follow its rim: the rebase closes the cage under their rule.
    if let Some(fill) = f.fill.clone() {
        let besides = Besides::of(&[&split]);
        return write_rebased(s, cmd, &f, &fill, split.definition, besides);
    }
    let ruled = split.definition.attach_rule_closed(&f.attached).map_err(|e| bad(cmd, e.to_string()))?;
    let besides = Besides::of(&[&split, &ruled]);
    let attached = f.attached.clone();
    write_fitted(s, cmd, &f, ruled.definition, &attached, false, &besides)
}

/// `surface.tspline.merge`: make the grid squares that hold the given parameter points one. With
/// a side attached, the cage is refined again where the side needs it, and a merge that refinement
/// would undo is refused with a tip (`Definition::merge_ruled`).
fn merge(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.tspline.merge";
    let q: SquaresParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let (f, picked) = squares(s, p, q.squares, cmd)?;
    let ruled = current_cage(s, cmd, &f)?.merge_ruled(&picked, &f.attached).map_err(|e| bad(cmd, e.to_string()))?;
    let besides = Besides::of(&[&ruled]);
    // A fill's sides follow its rim: the rebase closes the cage under their rule.
    if let Some(fill) = f.fill.clone() {
        return write_rebased(s, cmd, &f, &fill, ruled.definition, besides);
    }
    let attached = f.attached.clone();
    write_fitted(s, cmd, &f, ruled.definition, &attached, false, &besides)
}

/// `surface.tspline.attach`: tie a side of the cage to a chain of another body's edges, or at G0
/// to sketch curves.
fn attach(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.tspline.attach";
    let q: AttachParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let f = tspline_feature(s, p, cmd)?;
    not_for_fill(&f, cmd, FILL_SIDES)?;
    let (chart, side) = chart_param(&f, q.chart, side_param(&q.side, cmd)?, cmd)?;
    let order = crate::params::continuity(cmd, p.get("order"), "`order`", Construction::TsplineAttach)?;
    let saved = f.attached.iter().find(|a| a.side == side && a.chart == chart);
    let tie = match (&q.edges, &q.curves, saved) {
        (Some(_), Some(_), _) => return Err(bad(cmd, MIXED)),
        // A change of order: the side keeps its chain and pinned faces, kept in the feature's
        // frame as saved. A side along curves stays at G0.
        (None, None, Some(saved)) => {
            if q.body.is_some() {
                return Err(bad(cmd, "`body` goes with `edges`: give both to attach the side to other edges"));
            }
            if saved.body().is_none() && order > Continuity::G0 {
                return Err(bad(cmd, ts::curves_touch_only(chart, side)));
            }
            Attachment { order, ..saved.clone() }
        }
        (None, None, None) => {
            return Err(bad(cmd, format!("pick the edges or curves to attach the side to: {} is not attached", ts::side_name(chart, side))));
        }
        (None, Some(picked), _) => {
            if q.body.is_some() {
                return Err(bad(cmd, MIXED));
            }
            if order > Continuity::G0 {
                return Err(bad(cmd, ts::curves_touch_only(chart, side)));
            }
            let curves = curve_params(s, &f, picked, p, cmd)?;
            Attachment { side, chart, to: AttachTo::Curves { curves }, order, pins: Vec::new(), edge_orders: Vec::new(), band: None }
        }
        (Some(picks), None, _) => {
            if picks.is_empty() || picks.len() > MAX_CHAIN_PICKS {
                return Err(bad(cmd, format!("`edges` must list 1 to {MAX_CHAIN_PICKS} points on the chain's edges")));
            }
            // The picks are kept in the feature's frame, where the sheet is built.
            let edges: Vec<Vec3> = picks.iter().map(|e| solidcraft_doc::apply_point(&f.to_frame, e.0)).collect();
            if edges.iter().any(|e| !e.is_finite()) {
                return Err(bad(cmd, "`edges` must be finite points"));
            }
            let body = match q.body.as_deref().map(str::trim).filter(|b| !b.is_empty()) {
                Some(b) => b.to_string(),
                None => edge_body(s, &f, &edges, cmd)?,
            };
            before_feature(s, &f, &body, cmd)?;
            let body = BodyName::from(body);
            // A side attached again to the same body keeps its pinned faces; the kernel skips a
            // pin whose edge is not on the new chain. Another body's edges are not the pins' edges.
            // Its edges' own orders are kept likewise, for the edges the new chain still holds
            // (`ts::named` drops the others).
            let (pins, edge_orders) = saved.filter(|a| a.body() == Some(&body)).map(|a| (a.pins.clone(), a.edge_orders.clone())).unwrap_or_default();
            // The edges' names are read below, from the model the picks were made on.
            let to = AttachTo::Edges { body, edges: edges.into_iter().map(Position).collect(), edge_names: Vec::new() };
            // The side keeps a band it was given.
            let band = saved.and_then(|a| a.band);
            Attachment { side, chart, to, order, pins, edge_orders, band }
        }
    };
    let mut attached: Vec<Attachment> = f.attached.iter().filter(|a| !(a.side == side && a.chart == chart)).cloned().collect();
    attached.push(tie);
    attached.sort_by_key(|a| (a.chart, a.side));
    // The new chain is kept by its edges' names, as a fillet keeps its edges, or by its curves'
    // sketches and ids; an order-only change keeps the names it has.
    let attached = named(s, cmd, &f, &attached)?;
    let ruled = f.definition.attach_rule_closed(&attached).map_err(|e| bad(cmd, e.to_string()))?;
    let besides = Besides::of(&[&ruled]).on(chart, side);
    write_fitted(s, cmd, &f, ruled.definition, &attached, true, &besides)
}

/// The body whose edges the chain's first point picks, as `f`'s component sees the model before
/// it: the one body with an edge there.
fn edge_body(s: &mut Session, f: &Found, edges: &[Vec3], cmd: &str) -> Result<String> {
    let first = edges.first().copied().ok_or_else(|| bad(cmd, "`edges` must list points on the chain's edges"))?;
    s.flush_deferred_edits();
    let st = s.model.state_before(f.id);
    let shown = solidcraft_doc::state_in_frame(&s.doc, &st, f.component)?;
    let owner = super::sketch_project::edge_owner(&shown, first)
        .map_err(|_| bad(cmd, "the first point of `edges` lies on edges of more than one body: name the one to attach to with `body`"))?;
    if owner.is_empty() {
        // On an edge of a body made after the T-spline (not the sheet itself): say so, with the tip.
        let mut later = (*s.model.state()).clone();
        later.bodies.retain(|b| st.body(&b.name).is_none() && b.feature != f.id);
        let later_shown = solidcraft_doc::state_in_frame(&s.doc, &later, f.component)?;
        if let Ok(body) = super::sketch_project::edge_owner(&later_shown, first)
            && !body.is_empty()
        {
            return Err(bad(cmd, not_before_message(s, f, &body)));
        }
        return Err(bad(cmd, "no body before the T-spline has an edge at the first point of `edges`"));
    }
    Ok(owner)
}

/// Refuse `body` unless it is in the model just before `f`, the model the sheet is built in: a
/// body made after the T-spline is refused naming the feature that makes it, with the tip to move
/// the T-spline after that feature (the timeline is never reordered for the user); a body the
/// model does not have at all, plainly.
fn before_feature(s: &mut Session, f: &Found, body: &str, cmd: &str) -> Result<()> {
    s.flush_deferred_edits();
    if s.model.state_before(f.id).body(body).is_some() {
        return Ok(());
    }
    if s.model.state().body(body).is_none() {
        return Err(bad(cmd, format!("no body named `{body}`")));
    }
    Err(bad(cmd, not_before_message(s, f, body)))
}

/// The sketch curves `picked` names (the raw `curves` of `p`, whose sketches may be ids or
/// names), each checked against the model just before `f`: its sketch there (one made after the
/// T-spline is refused naming it, with the tip to move the T-spline after it; the timeline is never
/// reordered for the user), and its curve one of that sketch's. Whether the curves run end to end,
/// and are exact, is the definition's and the kernel's to say.
fn curve_params(s: &mut Session, f: &Found, picked: &[AttachCurve], p: &Value, cmd: &str) -> Result<Vec<AttachedCurve>> {
    if picked.is_empty() || picked.len() > MAX_CHAIN_PICKS {
        return Err(bad(cmd, format!("`curves` must list 1 to {MAX_CHAIN_PICKS} sketch curves")));
    }
    s.flush_deferred_edits();
    let st = s.model.state_before(f.id);
    let mut out = Vec::with_capacity(picked.len());
    for (k, c) in picked.iter().enumerate() {
        let raw = p.get("curves").and_then(|v| v.get(k)).and_then(|v| v.get("sketch"));
        let id = super::edit::feature_id(s, raw, cmd)?;
        let name = s.doc.feature(id).map(|g| g.name.clone()).unwrap_or_default();
        if !s.doc.feature(id).is_some_and(|g| matches!(g.kind, FeatureKind::Sketch { .. })) {
            return Err(bad(cmd, format!("`curves`: {name} is not a sketch")));
        }
        let Some(solved) = st.sketch(id) else {
            return Err(bad(cmd, sketch_not_before_message(s, f, id)));
        };
        let curve = c.curve.trim();
        if !solved.sketch.wires.iter().any(|w| w.id == curve) && solved.sketch.curve_index(curve).is_none() {
            return Err(bad(cmd, format!("`curves`: {name} has no curve `{curve}`")));
        }
        out.push(AttachedCurve { sketch: SketchId(id), curve: curve.to_string() });
    }
    Ok(out)
}

/// What an attachment to curves of sketch `sketch`, in the design but not in the model before `f`,
/// is told.
fn sketch_not_before_message(s: &Session, f: &Found, sketch: u64) -> String {
    let t = &f.name;
    let name = s.doc.feature(sketch).map(|g| g.name.clone()).unwrap_or_default();
    match feature_after(s, f.id, sketch) {
        Some(_) => format!(
            "{name} is after {t} in the timeline, so its curves can't be attached. Tip: move {t} after {name} in the timeline, then attach to its curves."
        ),
        None => format!(
            "{name} isn't in the model before {t} in the timeline, so its curves can't be attached. Tip: move {t} after {name}, then attach to its curves."
        ),
    }
}

/// What an attachment to `body`, in the model but not before `f`, is told.
fn not_before_message(s: &Session, f: &Found, body: &str) -> String {
    let t = &f.name;
    match made_after(s, f.id, body) {
        Some(maker) => format!(
            "{body} is made after {t} in the timeline (by {maker}), so its edges can't be attached. Tip: move {t} after {maker} in the timeline, then attach to its edges."
        ),
        None => format!(
            "{body} is not in the model before {t} in the timeline, so its edges can't be attached. Tip: move {t} after the feature that makes {body}, then attach to its edges."
        ),
    }
}

/// The name of the feature that makes `body` in the model, when it comes after feature `feature`
/// in the timeline: what to move `feature` after so it can use the body. None when the body is
/// not in the model or its feature is not after `feature`.
pub fn made_after(s: &Session, feature: u64, body: &str) -> Option<String> {
    let maker = s.model.state().body(body)?.feature;
    feature_after(s, feature, maker)
}

/// The name of feature `other` when it comes after feature `feature` in the timeline: what to move
/// `feature` after so it can use what `other` makes (a body, or a sketch's curves). None when
/// either is not in the timeline or `other` is not after `feature`.
pub fn feature_after(s: &Session, feature: u64, other: u64) -> Option<String> {
    let at = |id: u64| s.doc.features.iter().position(|g| g.id == id);
    if at(other)? <= at(feature)? {
        return None;
    }
    s.doc.feature(other).map(|g| g.name.clone())
}

/// `surface.tspline.band`: give an attached side its own continuity band (a thin band's fraction of
/// the first cell, or Spread). The band's lines are derived on every rebuild, so the saved cage is
/// fitted again and nothing else. A thin band with no room on the grid is refused.
fn band(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.tspline.band";
    let q: BandParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let f = tspline_feature(s, p, cmd)?;
    not_for_fill(&f, cmd, FILL_SIDES)?;
    let (chart, side) = chart_param(&f, q.chart, side_param(&q.side, cmd)?, cmd)?;
    let wanted = match &q.band {
        Value::String(w) if w.trim().eq_ignore_ascii_case("spread") => ts::Band::SPREAD,
        Value::Number(n) => match n.as_f64().filter(|f| f.is_finite() && (BAND_LEAST..=BAND_MOST).contains(f)) {
            Some(f) => ts::Band::Thin(f),
            None => return Err(bad(cmd, format!("`band` is a fraction of the first cell from {BAND_LEAST} to {BAND_MOST}, or \"spread\""))),
        },
        _ => return Err(bad(cmd, format!("`band` is a fraction of the first cell from {BAND_LEAST} to {BAND_MOST}, or \"spread\""))),
    };
    let Some(a) = f.attached.iter().find(|a| a.side == side && a.chart == chart) else {
        return Err(bad(cmd, format!("{} is not attached", ts::side_name(chart, side))));
    };
    if a.top_order() == Continuity::G0 {
        return Err(bad(
            cmd,
            format!(
                "{} meets its chain at Touch, which has no band: the band is how far a change of tangent reaches. Tip: attach it at Tangent or Curvature first.",
                ts::side_name(chart, side)
            ),
        ));
    }
    if a.band.unwrap_or(ts::Band::SPREAD) == wanted {
        return reply(cmd, &f, &f.definition, &Besides::default().on(chart, side));
    }
    let attached: Vec<Attachment> = f
        .attached
        .iter()
        .map(|x| if x.side == side && x.chart == chart { Attachment { band: Some(wanted), ..x.clone() } } else { x.clone() })
        .collect();
    let ruled = f.definition.attach_rule_closed(&attached).map_err(|e| bad(cmd, e.to_string()))?;
    let besides = Besides::of(&[&ruled]).on(chart, side);
    let made = build(s, cmd, &f, &ruled.definition, &attached)?;
    if matches!(wanted, ts::Band::Thin(_)) && ts::unfit_bands(&attached, &made.seams).iter().any(|x| x.side == side && x.chart == chart) {
        return Err(bad(
            cmd,
            format!("a thin band has no room beside {}: a star point stands too near it. {}", ts::side_name(chart, side), ts::BAND_ROOM),
        ));
    }
    let definition = ruled.definition.fitted(made.cage).map_err(|e| bad(cmd, e.to_string()))?;
    write(s, cmd, &f, &definition, Some(&attached), &besides)
}

/// `surface.tspline.detach`: untie an attached side. The cage keeps its points as the sheet shown
/// is built from them, fitted to the chains as they are now, a thin band's lines included (the
/// shape is kept exactly).
fn detach(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.tspline.detach";
    let q: DetachParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let f = tspline_feature(s, p, cmd)?;
    not_for_fill(&f, cmd, FILL_SIDES)?;
    let (chart, side) = chart_param(&f, q.chart, side_param(&q.side, cmd)?, cmd)?;
    if !f.attached.iter().any(|a| a.side == side && a.chart == chart) {
        return Err(bad(cmd, format!("{} is not attached", ts::side_name(chart, side))));
    }
    // Fitted with every side still attached: the saved cage keeps only the last edit's fit, and a
    // chain may have moved since. A sheet that does not build keeps the saved cage, so a broken
    // attachment can still be detached.
    // The cage the sheet is built from, thin bands' lines included, so the shape is kept exactly.
    // Only the detached side's band is kept in the cage so: a band is a fraction of the first cell,
    // so a side that stays attached would measure its own from its saved lines, and be narrower. It
    // is built at Touch, as a saved cage has a thin side, and gets its band back with its order.
    let detached = |a: &Attachment| a.side == side && a.chart == chart;
    let at_touch: Vec<Attachment> = f
        .attached
        .iter()
        .map(|a| match a.band {
            Some(ts::Band::Thin(_)) if !detached(a) => Attachment { order: Continuity::G0, band: None, edge_orders: Vec::new(), ..a.clone() },
            _ => a.clone(),
        })
        .collect();
    let kept = |s: &mut Session, attached: &[Attachment]| {
        build(s, cmd, &f, &f.definition, attached).and_then(|made| f.definition.fitted(made.banded).map_err(|e| bad(cmd, e.to_string())))
    };
    let definition = kept(s, &at_touch).or_else(|_| kept(s, &f.attached)).unwrap_or_else(|_| f.definition.clone());
    let attached: Vec<Attachment> = f.attached.iter().filter(|a| !detached(a)).cloned().collect();
    let besides = Besides::default().on(chart, side);
    let failing = s.model.result(f.id).is_some_and(|r| r.error.is_some());
    // Another side may have lost its edges too: a sheet that failed already is saved without this
    // side and fails still, so its lost sides are detached one by one. An edit of the feature is
    // refused where it fails after, so this one is written straight into it. A sheet that builds is
    // never left failing.
    if failing && !attached.is_empty() && build(s, cmd, &f, &definition, &attached).is_err() {
        if let Some(FeatureKind::SurfaceTspline { definition: saved, attached: sides, .. }) = s.doc_mut().feature_mut(f.id).map(|x| &mut x.kind) {
            **saved = definition.clone();
            *sides = attached;
        }
        s.refresh();
        return reply(cmd, &f, &definition, &besides);
    }
    write_fitted(s, cmd, &f, definition, &attached, true, &besides)
}

/// `surface.tspline.continue`: pin (or unpin) the face an attached edge with two faces continues.
fn continue_face(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.tspline.continue";
    let q: ContinueParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let f = tspline_feature(s, p, cmd)?;
    not_for_fill(&f, cmd, FILL_SIDES)?;
    let (chart, side) = chart_param(&f, q.chart, side_param(&q.side, cmd)?, cmd)?;
    if !f.attached.iter().any(|a| a.side == side && a.chart == chart) {
        return Err(bad(cmd, format!("{} is not attached", ts::side_name(chart, side))));
    }
    let edge = solidcraft_doc::apply_point(&f.to_frame, q.edge.0);
    let face = q.face.map(|at| solidcraft_doc::apply_point(&f.to_frame, at.0));
    let made = build(s, cmd, &f, &f.definition, &f.attached)?;
    // The saved pins as their names find them now, matched to the widgets of this build; the new
    // pin is then named by its edge and face.
    s.flush_deferred_edits();
    let st = s.model.state_before(f.id);
    let now = ts::found(&s.doc, &st, f.component, &f.attached).map_err(|e| bad(cmd, e.to_string()))?;
    let attached = ts::with_pin(&now, &made.flips, chart, side, edge, face).map_err(|e| bad(cmd, e.to_string()))?;
    let attached = named(s, cmd, &f, &attached)?;
    let definition = f.definition.clone();
    write_fitted(s, cmd, &f, definition, &attached, true, &Besides::default().on(chart, side))
}

/// `surface.tspline.edge_order`: give one edge of an attached side's chain of edges its own order,
/// or, at the side's own order, take it away. The cage is refined for the side's highest order,
/// and the side fitted again; a change that changes nothing (Touch on a side along sketch curves,
/// the side's order on an edge that has none of its own) writes nothing. A fill or a replacement
/// is [`write_reordered`]'s.
fn edge_order(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.tspline.edge_order";
    let q: EdgeOrderParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let f = tspline_feature(s, p, cmd)?;
    if let Some(fill) = f.fill.clone() {
        return write_reordered(s, cmd, &f, &fill, &q, p);
    }
    let (Some(side), Some(edge)) = (&q.side, &q.edge) else {
        return Err(bad(
            cmd,
            "give `side` and `edge`: only a fill or a replacement changes a whole side or every edge here. Tip: surface.tspline.attach with `order` changes an attached side",
        ));
    };
    if q.order.trim() == AS_FACE {
        return Err(bad(cmd, "`order` as_face is for a T-spline that replaced a face. Tip: choose g0, g1 or g2"));
    }
    let (chart, side) = chart_param(&f, q.chart, side_param(side, cmd)?, cmd)?;
    let order = crate::params::continuity(cmd, p.get("order"), "`order`", Construction::TsplineAttach)?;
    let edge = solidcraft_doc::apply_point(&f.to_frame, edge.0);
    s.flush_deferred_edits();
    let st = s.model.state_before(f.id);
    let attached = ts::with_edge_order(&s.doc, &st, f.component, &f.attached, chart, side, edge, order).map_err(|e| bad(cmd, e.to_string()))?;
    // Each side's edges with their own orders, by name: what this command changes.
    let own = |a: &[Attachment]| {
        a.iter().map(|a| (a.chart, a.side, a.edge_orders.iter().map(|e| (e.edge_name.clone(), e.order)).collect::<Vec<_>>())).collect::<Vec<_>>()
    };
    if own(&attached) == own(&f.attached) {
        return reply(cmd, &f, &f.definition, &Besides::default().on(chart, side));
    }
    let ruled = f.definition.attach_rule_closed(&attached).map_err(|e| bad(cmd, e.to_string()))?;
    let besides = Besides::of(&[&ruled]).on(chart, side);
    write_fitted(s, cmd, &f, ruled.definition, &attached, true, &besides)
}

/// The body whose edges the fill's picks `edges` (in the active component's frame) lie on, as that
/// component sees the model `shown`: the one body with an edge at every pick. Picks on edges of
/// several bodies are refused, as are picks on no body's edge.
fn rim_body(shown: &solidcraft_doc::ModelState, edges: &[Vec3], cmd: &str) -> Result<String> {
    let mut owners: Vec<String> = Vec::new();
    for &at in edges {
        let owner = super::sketch_project::edge_owner(shown, at)
            .map_err(|_| bad(cmd, "a point of `edges` lies on edges of more than one body: name the one to fill with `body`"))?;
        if owner.is_empty() {
            return Err(bad(cmd, "a point of `edges` is on no edge of a body in the model"));
        }
        if !owners.contains(&owner) {
            owners.push(owner);
        }
    }
    match owners.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(bad(cmd, "`edges` must list points on the edges round the opening")),
        many => Err(bad(
            cmd,
            format!(
                "The picked edges lie on {} bodies ({}), and a fill covers an opening of one body. Tip: stitch the bodies into one first, or pick the edges of one body.",
                many.len(),
                many.join(", ")
            ),
        )),
    }
}

/// A fill's layout family as the reply words it.
fn family_word(f: TFillFamily) -> &'static str {
    match f {
        TFillFamily::OGrid => "o_grid",
        TFillFamily::CornerRing => "corner_ring",
        TFillFamily::Lens => "lens",
        TFillFamily::Fan(_) => "fan",
        TFillFamily::OneChart => "one_chart",
        TFillFamily::Cut(_) => "cut",
        TFillFamily::Ring => "ring",
        TFillFamily::Pieces(_) => "pieces",
    }
}

/// `surface.tspline.fill`: fill the opening the picked edges close round with a T-spline Surface,
/// sewn into their body unless `join` is false. Every parameter is checked, and the fill built,
/// before the feature is added: a refusal leaves the design as it was.
fn fill(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.tspline.fill";
    let q: FillParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    if q.edges.is_empty() || q.edges.len() > MAX_CHAIN_PICKS {
        return Err(bad(cmd, format!("`edges` must list 1 to {MAX_CHAIN_PICKS} points on the edges round the opening")));
    }
    let spans = q.spans.unwrap_or(2);
    if !FILL_SPANS.contains(&spans) {
        return Err(bad(cmd, format!("`spans` must be a whole number from {} to {}", FILL_SPANS.start(), FILL_SPANS.end())));
    }
    let degree = q.degree.unwrap_or(3);
    if !DEGREES.contains(&degree) {
        return Err(bad(cmd, "`degree` must be 1 or 3"));
    }
    // Tangent by default; a linear cage meets its rim at Touch only.
    let order = match p.get("order") {
        None | Some(Value::Null) => {
            if degree == 1 {
                Continuity::G0
            } else {
                Continuity::G1
            }
        }
        v => crate::params::continuity(cmd, v, "`order`", Construction::TsplineAttach)?,
    };
    // The picks are kept in the active component's frame, where the fill is built and saved.
    let frame = s.active_component_frame();
    let to_frame = solidcraft_doc::mat_inverse(&frame).ok_or_else(|| bad(cmd, "the active component is placed by a transform with no inverse"))?;
    let local = |at: &Point3| solidcraft_doc::apply_point(&to_frame, at.0);
    let edges: Vec<Vec3> = q.edges.iter().map(local).collect();
    let mut edge_orders: Vec<EdgeOrder> = Vec::new();
    for (k, own) in q.orders.iter().flatten().enumerate() {
        let raw = p.get("orders").and_then(|v| v.get(k)).and_then(|v| v.get("order"));
        let g = crate::params::continuity(cmd, raw, "an edge's `order`", Construction::TsplineAttach)?;
        edge_orders.push(EdgeOrder { edge: Position(local(&own.edge)), edge_name: String::new(), order: g });
    }
    let mut corners: Vec<RimCorner> = Vec::new();
    for c in q.corners.iter().flatten() {
        let class = mark_class(&c.class).ok_or_else(|| bad(cmd, "a mark's `as` must be corner or straight"))?;
        corners.push(RimCorner { edge_name: String::new(), at: Position(local(&c.at)), class });
    }
    if edges.iter().chain(edge_orders.iter().map(|e| &e.edge.0)).chain(corners.iter().map(|c| &c.at.0)).any(|e| !e.is_finite()) {
        return Err(bad(cmd, "`edges`, `orders` and `corners` must be finite points"));
    }
    if degree == 1 && edge_orders.iter().map(|e| e.order).fold(order, Continuity::max) > Continuity::G0 {
        return Err(bad(cmd, "A linear fill meets its rim at Touch (g0) only. Tip: use degree 3 for Tangent or Curvature."));
    }
    let join = q.join.unwrap_or(true);
    s.flush_deferred_edits();
    let st = s.model.state();
    let shown = solidcraft_doc::state_in_frame(&s.doc, &st, s.active_component)?;
    let body = match q.body.as_deref().map(str::trim).filter(|b| !b.is_empty()) {
        Some(b) if shown.body(b).is_some() => b.to_string(),
        Some(b) => return Err(bad(cmd, format!("no body named `{b}` in the model"))),
        None => rim_body(&shown, &edges, cmd)?,
    };
    let rim = Rim {
        body: BodyName::from(body.clone()),
        edges: edges.into_iter().map(Position).collect(),
        edge_names: Vec::new(),
        order,
        edge_orders,
        corners,
    };
    let (definition, start, made) = ts::fill_new(&s.doc, &st, s.active_component, &rim, spans, degree, join).map_err(|e| bad(cmd, e.to_string()))?;
    let sewn = join.then(|| Sewn { body: BodyName::from(body), face: None });
    let kind = FeatureKind::SurfaceTspline { definition: Box::new(definition), attached: Vec::new(), sewn, start: Some(start) };
    // Built in the active component's frame already: added as it is.
    let mut v = add_feature_local(s, p, kind)?;
    with_layout(&mut v, &made, &frame, cmd)?;
    Ok(v)
}

/// A fill's or replacement's feature reply `v` (as `add_feature` gave it) with its layout and how
/// each side meets its edges (`TsplineFillResult`), points placed in the world by `frame`.
fn with_layout(v: &mut Value, made: &TFilled<solidcraft_kernel::Body>, frame: &solidcraft_doc::Mat, cmd: &str) -> Result<()> {
    let layout = layout_reply(made, frame);
    let seams = made
        .seams
        .iter()
        .map(|m| TsplineFillSeam {
            chart: m.chart,
            side: Side::from_kernel(m.side).as_str().into(),
            exact: m.exact,
            gap: m.gap,
            angle_deg: m.angle.to_degrees(),
        })
        .collect::<Vec<TsplineFillSeam>>();
    if let Some(o) = v.as_object_mut() {
        o.insert("layout".into(), solidcraft_doc::json_layout::to_value(layout).map_err(|e| bad(cmd, e.to_string()))?);
        o.insert("seams".into(), solidcraft_doc::json_layout::to_value(seams).map_err(|e| bad(cmd, e.to_string()))?);
    }
    Ok(())
}

/// A fill's layout as a reply and the net give it, points placed in the world by `frame`.
fn layout_reply(made: &TFilled<solidcraft_kernel::Body>, frame: &solidcraft_doc::Mat) -> TsplineFillLayout {
    let world = |at: Vec3| -> [f64; 3] {
        let w = solidcraft_doc::apply_point(frame, at);
        [w.x, w.y, w.z]
    };
    TsplineFillLayout {
        family: family_word(made.layout.family).into(),
        charts: made.layout.charts,
        stars: made.layout.stars.iter().map(|&(at, valence)| TsplineFillStar { at: world(at), valence }).collect(),
        corners: made.layout.corners.iter().map(|&at| world(at)).collect(),
        splits: made.layout.splits,
        split_vertices: made.layout.split_vertices.iter().map(|&at| world(at)).collect(),
        split_points: made.layout.split_points.iter().map(|&at| world(at)).collect(),
        passed_reflex: made.layout.passed_reflex.iter().map(|&at| world(at)).collect(),
        degenerate_corners: made
            .layout
            .degenerate_corners
            .iter()
            .map(|&(at, holds)| TsplineFillHold { at: world(at), holds: holds.as_str().into() })
            .collect(),
    }
}

/// The body with a face at `at` (in the active component's frame) as that component sees the
/// model `shown`: the one body that has one. None, or several, are refused.
fn face_body(shown: &solidcraft_doc::ModelState, at: Vec3, cmd: &str) -> Result<String> {
    let owners: Vec<&str> = shown
        .bodies
        .iter()
        .filter(|b| !b.body.is_mesh() && b.body.face_at(at, (b.body.size() * 1e-3).max(1e-3)).is_some())
        .map(|b| b.name.as_str())
        .collect();
    match owners.as_slice() {
        [one] => Ok((*one).to_string()),
        [] => Err(bad(cmd, "`face` is on no face of a body in the model: pick the face to replace")),
        many => Err(bad(cmd, format!("`face` lies on faces of {} bodies ({}): name the one to replace with `body`", many.len(), many.join(", ")))),
    }
}

/// `surface.tspline.replace`: replace the face at `face` with a T-spline Surface,
/// laid out on its loops, fitted to it, met at its edges and sewn back in its place. Every
/// parameter is checked, and the replacement built, before the feature is added: a refusal leaves
/// the design as it was.
fn replace(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.tspline.replace";
    let q: ReplaceParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let spans = q.spans.unwrap_or(4);
    if !FILL_SPANS.contains(&spans) {
        return Err(bad(cmd, format!("`spans` must be a whole number from {} to {}", FILL_SPANS.start(), FILL_SPANS.end())));
    }
    let degree = q.degree.unwrap_or(3);
    if !DEGREES.contains(&degree) {
        return Err(bad(cmd, "`degree` must be 1 or 3"));
    }
    // As the old face met its neighbours by default; a linear cage at Touch only.
    let order = match p.get("order") {
        None | Some(Value::Null) => (degree == 1).then_some(Continuity::G0),
        v => Some(crate::params::continuity(cmd, v, "`order`", Construction::TsplineAttach)?),
    };
    let frame = s.active_component_frame();
    let to_frame = solidcraft_doc::mat_inverse(&frame).ok_or_else(|| bad(cmd, "the active component is placed by a transform with no inverse"))?;
    let local = |at: &Point3| solidcraft_doc::apply_point(&to_frame, at.0);
    let at = local(&q.face);
    let mut edge_orders: Vec<EdgeOrder> = Vec::new();
    for (k, own) in q.orders.iter().flatten().enumerate() {
        let raw = p.get("orders").and_then(|v| v.get(k)).and_then(|v| v.get("order"));
        let g = crate::params::continuity(cmd, raw, "an edge's `order`", Construction::TsplineAttach)?;
        edge_orders.push(EdgeOrder { edge: Position(local(&own.edge)), edge_name: String::new(), order: g });
    }
    if !at.is_finite() || edge_orders.iter().any(|e| !e.edge.is_finite()) {
        return Err(bad(cmd, "`face` and `orders` must be finite points"));
    }
    if degree == 1 && edge_orders.iter().map(|e| e.order).chain(order).any(|g| g > Continuity::G0) {
        return Err(bad(cmd, "A linear replacement meets the face's neighbours at Touch (g0) only. Tip: use degree 3 for Tangent or Curvature."));
    }
    s.flush_deferred_edits();
    let st = s.model.state();
    let shown = solidcraft_doc::state_in_frame(&s.doc, &st, s.active_component)?;
    let body = match q.body.as_deref().map(str::trim).filter(|b| !b.is_empty()) {
        Some(b) if shown.body(b).is_some() => b.to_string(),
        Some(b) => return Err(bad(cmd, format!("no body named `{b}` in the model"))),
        None => face_body(&shown, at, cmd)?,
    };
    let (definition, start, sewn, made) =
        ts::replace_new(&s.doc, &st, s.active_component, &BodyName::from(body), at, order, edge_orders, spans, degree)
            .map_err(|e| bad(cmd, e.to_string()))?;
    let kind = FeatureKind::SurfaceTspline { definition: Box::new(definition), attached: Vec::new(), sewn: Some(sewn), start: Some(start) };
    let mut v = add_feature_local(s, p, kind)?;
    with_layout(&mut v, &made.filled, &frame, cmd)?;
    let fit = TsplineReplaceFit {
        worst: made.fit.worst,
        mean: made.fit.mean,
        stations: made.fit.stations,
        left_out: made.fit.left_out,
        text: solidcraft_doc::display_units::format_length(made.fit.worst, &s.doc.units, 6),
    };
    if let Some(o) = v.as_object_mut() {
        o.insert("fit".into(), solidcraft_doc::json_layout::to_value(fit).map_err(|e| bad(cmd, e.to_string()))?);
    }
    Ok(v)
}

/// A rim mark's word: `corner` or `straight`.
fn mark_class(word: &str) -> Option<MarkClass> {
    match word.trim() {
        "corner" => Some(MarkClass::Corner),
        "straight" => Some(MarkClass::Straight),
        _ => None,
    }
}

/// How far apart, in mm, two points of a rim are one mark: far above rounding, far below what a user
/// could mean by two marks.
const SAME_MARK: f64 = 1e-4;

/// `surface.tspline.mark`: add a mark on a fill's rim where there is none, change the one there,
/// take it away (`none`), or move it (`to`; a layout's own turn moved becomes a mark). A mark changes the layout, so the fill is laid out again from its rim, its
/// cage the new start: shaping it had is lost, as filling the opening again loses it.
fn mark(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.tspline.mark";
    let q: MarkParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let f = tspline_feature(s, p, cmd)?;
    let Some(fill) = f.fill.clone().filter(|x| x.start.kind == StartKind::Fill) else {
        return Err(bad(cmd, format!("{} is not a fill: only a fill's rim takes marks. Tip: make one with surface.tspline.fill.", f.name)));
    };
    let Some(rim) = fill.start.rim.clone() else { return Err(bad(cmd, format!("{}: the saved fill has no rim: it is malformed", f.name))) };
    let class = match q.class.trim() {
        "none" => None,
        word => Some(mark_class(word).ok_or_else(|| bad(cmd, "`as` must be corner, straight or none"))?),
    };
    let at = solidcraft_doc::apply_point(&f.to_frame, q.at.0);
    if !at.is_finite() {
        return Err(bad(cmd, "`at` must be a finite point"));
    }
    // The mark there: within a hair of `at`, as its marker gives it, however far from the origin.
    let mut corners = rim.corners.clone();
    let there = corners.iter().position(|c| c.at.0.dist(at) <= SAME_MARK);
    // A move (`to`): the mark at `at` goes there, or where `at` has none (a layout's own turn or
    // corner), a new one does; named again by the edge at its new place, as a new mark is.
    if let Some(to) = q.to {
        let to = solidcraft_doc::apply_point(&f.to_frame, to.0);
        if !to.is_finite() {
            return Err(bad(cmd, "`to` must be a finite point"));
        }
        let Some(class) = class else {
            return Err(bad(cmd, "`to` moves a mark, so `as` must be corner or straight. Tip: leave `to` out to take the mark away"));
        };
        if corners.iter().enumerate().any(|(k, c)| Some(k) != there && c.at.0.dist(to) <= SAME_MARK) {
            return Err(bad(cmd, "There is a mark at `to` already: two marks can't share a point. Tip: move it somewhere else on the rim"));
        }
        let moved = RimCorner { edge_name: String::new(), at: Position(to), class };
        match there.and_then(|k| corners.get_mut(k)) {
            Some(c) => *c = moved,
            None => corners.push(moved),
        }
    } else {
        match (there, class) {
            (Some(k), None) => {
                corners.remove(k);
            }
            (Some(k), Some(class)) => {
                if let Some(c) = corners.get_mut(k) {
                    c.class = class;
                }
            }
            (None, Some(class)) => corners.push(RimCorner { edge_name: String::new(), at: Position(at), class }),
            (None, None) => {
                return Err(bad(cmd, "There is no mark there to take away. Tip: give `at` as the mark's own point (the net's or the fill's layout)"));
            }
        }
    }
    if corners == rim.corners {
        return reply(cmd, &f, &f.definition, &Besides::default());
    }
    s.flush_deferred_edits();
    let st = s.model.state_before(f.id);
    let rim = Rim { corners, ..rim };
    let (definition, start, _) = ts::fill_new(&s.doc, &st, f.component, &rim, fill.start.spans, f.definition.degree[0], fill.sewn.is_some())
        .map_err(|e| bad(cmd, e.to_string()))?;
    write_fill(s, cmd, &f, &definition, &start, None, &Besides::default())
}

/// `surface.tspline.join`: sew a fill into the body of its rim, or keep it a sheet of its own.
/// The body takes the sewn body's place under its name, or gets its opening back.
/// Asking for what the fill already is changes nothing.
fn join(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.tspline.join";
    let q: JoinParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let f = tspline_feature(s, p, cmd)?;
    let Some(fill) = f.fill.clone().filter(|x| x.start.kind == StartKind::Fill) else {
        return Err(bad(
            cmd,
            format!(
                "{} is not a fill: only a fill of an opening is joined to its body (a replacement is always sewn in its face's place). Tip: make one with surface.tspline.fill.",
                f.name
            ),
        ));
    };
    if q.join == fill.sewn.is_some() {
        return reply(cmd, &f, &f.definition, &Besides::default());
    }
    let Some(body) = fill.start.target(None) else { return Err(bad(cmd, format!("{}: the saved fill has no rim: it is malformed", f.name))) };
    let sewn = q.join.then(|| Sewn { body: body.clone(), face: None });
    write_fill(s, cmd, &f, &f.definition, &fill.start, Some(sewn.as_ref()), &Besides::default())
}

#[cfg(test)]
#[path = "surface_tspline_tests.rs"]
mod tests;
