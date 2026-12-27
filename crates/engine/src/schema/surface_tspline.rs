//! Contracts for the T-spline Surface commands in `cmd/surface_tspline.rs` (#446):
//! `surface.tspline` makes one and returns `add_feature`'s reply, a
//! [`super::features::FeatureResult`]; `surface.tspline.move_points`, `surface.tspline.split` and
//! `surface.tspline.merge`
//! change one in place and return a [`TsplineEdited`], as do `surface.tspline.attach`,
//! `surface.tspline.detach`, `surface.tspline.continue` and `surface.tspline.edge_order`, which tie
//! a side of the cage to a chain of another body's edges or to sketch curves, untie it, choose the
//! face an attached edge continues and give one edge of the chain its own continuity, and
//! `surface.tspline.weight`, which changes control points' weights;
//! `surface.tspline.weight_range` reads the factors those weights may take
//! ([`TsplineWeightRange`]).
//!
//! A cage may have several charts: a square is then named in its chart,
//! `{chart, at}`, as `surface.tspline.net` lists it, and a plain `[s, t]` is chart 0's. Where 3, or
//! 5 and more, charts meet the cage has a star point: `surface.tspline` makes one with `sides`, the
//! net lists them (`stars`) and the sheet's sides (`sides`), and a split reply names the star
//! points whose rings it split (`round_star`). A side of such a sheet is a run of chart sides
//! between two corners of the sheet: attach, detach and continue take any of them by `chart` and
//! `side`, and name it as it is saved, by the run's lowest chart (the reply's `side`, a net side's
//! `run`).
//!
//! `surface.tspline.fill` fills an opening: a cage laid out for one
//! closed loop of a body's edges, started smooth inside it and met at each edge, by default sewn
//! into the body. It returns `add_feature`'s reply with the layout and how each side meets the rim
//! ([`TsplineFillResult`]). `surface.tspline.join` sews a fill into its body or takes it out
//! again, and returns a [`TsplineEdited`]. `surface.tspline.replace` replaces a face with a
//! T-spline Surface fitted to it and sewn in its place, and returns Fill's reply plus the fit
//! ([`TsplineReplaceResult`]).

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};
use solidcraft_doc::tspline_surface::{MAX_CHAIN_PICKS, MAX_PICKS, MAX_POINTS};

use super::features::FeatureResult;
use super::types::{FeatureCommon, IdOrName, Move3, PlaneParam, Point3, feature_common};

/// A new T-spline Surface: a flat grid of control points on a plane.
#[derive(Debug, solidcraft_derive::DeserializePath, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct TsplineParams {
    /// The plane the grid lies on (default XY): an origin plane, a construction plane, or
    /// `{origin, x_dir, y_dir}` / `{origin, normal}`.
    #[serde(default)]
    pub plane: Option<PlaneParam>,
    /// The grid's width along the plane's x direction and height along its y direction, in mm,
    /// each more than 0.
    pub size: [f64; 2],
    /// The number of grid squares along x and y, each a whole number from 1 to 64 (default 4 × 4).
    #[serde(default)]
    pub spans: Option<[usize; 2]>,
    /// The surface's degree each way: 1 or 3 (default 3, a smooth cubic).
    #[serde(default)]
    pub degree: Option<usize>,
    /// Centre the grid on the plane's origin (default true); false puts its corner there.
    #[serde(default)]
    pub centred: Option<bool>,
    /// The number of sides, 3 to 8 (default 4, the rectangle): another number makes a regular
    /// polygon inscribed in the `size` ellipse, a corner along +y, of one chart per side round a
    /// star point at its middle, each a kite of `spans[0]` × `spans[0]` squares (`spans[1]` is not
    /// read; a cubic polygon needs 2 or more).
    #[serde(default)]
    #[schemars(range(min = 3, max = 8))]
    pub sides: Option<usize>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Move control points of a T-spline Surface.
#[derive(Debug, solidcraft_derive::DeserializePath, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MovePointsParams {
    /// The T-spline Surface feature, by id or name.
    pub feature: IdOrName,
    /// The control points to move, each picked by a world point: the control point nearest it.
    #[schemars(length(min = 1, max = MAX_POINTS))]
    pub points: Vec<Point3>,
    /// The move for every picked point, `[dx, dy, dz]` in mm (give this or `to`).
    #[serde(default)]
    pub by: Option<Move3>,
    /// Where each picked point goes, one world point per pick, in mm (give this or `by`).
    #[serde(default)]
    #[schemars(length(min = 1, max = MAX_POINTS))]
    pub to: Option<Vec<Point3>>,
}

/// A grid square in a chart of the cage, named by a parameter point inside it.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChartSquare {
    /// The chart, from 0: a square's `chart` in `surface.tspline.net`.
    pub chart: usize,
    /// The parameter point `[s, t]` inside the square, in the chart's own parameters.
    pub at: [f64; 2],
}

/// A grid square, named by a parameter point inside it: `[s, t]` in chart 0 (a cage's only chart
/// unless it has several), or `{chart, at: [s, t]}` in any chart.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum SquarePick {
    /// `[s, t]`, in chart 0.
    At([f64; 2]),
    /// `{chart, at: [s, t]}`.
    InChart(ChartSquare),
}

impl SquarePick {
    /// The chart and the parameter point.
    pub fn chart_and_at(self) -> (usize, [f64; 2]) {
        match self {
            SquarePick::At(at) => (0, at),
            SquarePick::InChart(ChartSquare { chart, at }) => (chart, at),
        }
    }
}

/// Grid squares of a T-spline Surface to merge.
#[derive(Debug, solidcraft_derive::DeserializePath, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SquaresParams {
    /// The T-spline Surface feature, by id or name.
    pub feature: IdOrName,
    /// The grid squares, each named by a parameter point inside it: `[s, t]` in chart 0, or
    /// `{chart, at: [s, t]}`. Grid line `k` of a new grid has knot value `k`, so square `(i, j)`
    /// holds `[i + 0.5, j + 0.5]`.
    #[schemars(length(min = 1, max = MAX_PICKS))]
    pub squares: Vec<SquarePick>,
}

/// Grid squares of a T-spline Surface to split, and how each is cut.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SplitParams {
    /// The T-spline Surface feature, by id or name.
    pub feature: IdOrName,
    /// The grid squares, each named by a parameter point inside it: `[s, t]` in chart 0, or
    /// `{chart, at: [s, t]}`. Grid line `k` of a new grid has knot value `k`, so square `(i, j)`
    /// holds `[i + 0.5, j + 0.5]`.
    #[schemars(length(min = 1, max = MAX_PICKS))]
    pub squares: Vec<SquarePick>,
    /// How each square is cut (default `both`, in four).
    #[serde(default)]
    pub cut: Option<SplitCut>,
}

/// How a split cuts each square: in four, or in two along or across the row the squares make.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SplitCut {
    /// In four: a cross through its middle.
    #[default]
    Both,
    /// In two, by one line along the row: the way picked neighbours lie (beside it, or across a
    /// join), or for a square with none, its longer pair of sides. A row of squares beside an edge
    /// gains one row of points parallel to it.
    Lengthwise,
    /// In two, by one line across the row.
    Crosswise,
}

/// Read the control net of a T-spline Surface.
#[derive(Debug, solidcraft_derive::DeserializePath, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct NetParams {
    /// The T-spline Surface feature, by id or name.
    pub feature: IdOrName,
}

/// The words a side of the cage is named by.
fn side_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "string", "enum": ["s0", "s1", "t0", "t1"],
        "description": "A side of the cage: s0 the first grid line along s, s1 the last; t0 and t1 the same along t."})
}

/// [`side_schema`] where the side may be left out, or be null.
fn optional_side_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"enum": ["s0", "s1", "t0", "t1", null]})
}

/// The orders an attached side may meet its chain at. The schema is fixed, so it lists every
/// order the attachment means; the command takes those the active kernel builds
/// (`Construction::TsplineAttach`, through `built_by`), and G0 only across a linear side.
fn order_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "string", "enum": ["g0", "g1", "g2"],
        "description": "g0: the side runs along the chain; g1: also tangent to the faces beside it; g2: also matching their curvature. The orders the kernel builds, g0 only where the cage is linear across the side (s0 and s1 by its degree along s, t0 and t1 along t), and g0 only for sketch curves, which have no faces beside them."})
}

/// [`order_schema`] where the order may be left out, or be null.
fn optional_order_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"enum": ["g0", "g1", "g2", null]})
}

/// The orders `surface.tspline.edge_order` takes: an attached side's, and a replacement's
/// `as_face`.
fn order_or_face_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "string", "enum": ["g0", "g1", "g2", "as_face"],
        "description": "g0: the edge is only touched; g1: also tangent to the faces beside it; g2: also matching their curvature (g1 and g2 where the cage is cubic across the side, and not along sketch curves); as_face: for a T-spline that replaced a face, as the old face met it."})
}

/// A sketch curve a side runs along: a curve of a sketch, by the sketch and the curve's id.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AttachCurve {
    /// The sketch, planar or 3D, by id or name. It must be in the model before the T-spline in
    /// the timeline (the net's `attachable_sketches`).
    pub sketch: IdOrName,
    /// The curve's id in that sketch, as the sketch names it (`l1`, `s2`, `w3`).
    pub curve: String,
}

/// Attach a side of a T-spline Surface to a chain of another body's edges, or to sketch curves.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct AttachParams {
    /// The T-spline Surface feature, by id or name.
    pub feature: IdOrName,
    /// The side of the cage to attach.
    #[schemars(schema_with = "side_schema")]
    pub side: String,
    /// The chart whose side it is (default 0). On a cage of several charts, any chart side of a
    /// side of the sheet names the whole side (a run of chart sides between two corners of the
    /// sheet), saved by the run's lowest chart, as the net's `sides[].run` names it.
    #[serde(default)]
    pub chart: Option<usize>,
    /// The body whose edges the side meets (default: the body with an edge at the first point).
    #[serde(default)]
    pub body: Option<String>,
    /// World points on the chain's edges, one or more per edge, in mm. Each picks the edge it lies
    /// on, kept by its persistent name, so the side follows any change that keeps the edge. Left
    /// out with `curves`, an attached side keeps its chain (and pinned faces), and only `order`
    /// changes.
    #[serde(default)]
    #[schemars(length(min = 1, max = MAX_CHAIN_PICKS))]
    pub edges: Option<Vec<Point3>>,
    /// Sketch curves (planar or 3D) the side runs along, in place of `edges` and `body`, in any
    /// order and either way round: they must run end to end as one open chain. At g0 only: a curve
    /// has no faces beside it. Each is kept by its sketch and id, so the side follows edits of the
    /// sketch; a curve that is gone asks for the side's curves to be picked again.
    #[serde(default)]
    #[schemars(length(min = 1, max = MAX_CHAIN_PICKS))]
    pub curves: Option<Vec<AttachCurve>>,
    /// How the side meets the chain.
    #[schemars(schema_with = "order_schema")]
    pub order: String,
}

/// Change the weights of control points of a T-spline Surface.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WeightParams {
    /// The T-spline Surface feature, by id or name.
    pub feature: IdOrName,
    /// The control points to weight, each picked by a world point: the control point nearest it
    /// (not one an attached side locks).
    #[schemars(length(min = 1, max = MAX_POINTS))]
    pub points: Vec<Point3>,
    /// One factor for every picked point's weight, more than 0: above 1 pulls the surface towards
    /// the points, below 1 loosens it (give this or `to`).
    #[serde(default)]
    pub by: Option<f64>,
    /// Each picked point's new weight, one per pick, more than 0 (give this or `by`).
    #[serde(default)]
    #[schemars(length(min = 1, max = MAX_POINTS))]
    pub to: Option<Vec<f64>>,
}

/// Read the factors control points' weights of a T-spline Surface may be scaled by.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WeightRangeParams {
    /// The T-spline Surface feature, by id or name.
    pub feature: IdOrName,
    /// The control points, each picked by a world point: the control point nearest it.
    #[schemars(length(min = 1, max = MAX_POINTS))]
    pub points: Vec<Point3>,
}

/// The factors picked control points' weights may be scaled by (`surface.tspline.weight`'s `by`):
/// every factor from `min` to `max` keeps every weight within 1/8 to 8, the hidden frame points'
/// included, and the cage well formed. `min` is at most 1 and `max` at least 1.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TsplineWeightRange {
    /// The smallest factor.
    pub min: f64,
    /// The largest factor.
    pub max: f64,
}

/// Detach a side of a T-spline Surface.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DetachParams {
    /// The T-spline Surface feature, by id or name.
    pub feature: IdOrName,
    /// The attached side to detach.
    #[schemars(schema_with = "side_schema")]
    pub side: String,
    /// The chart whose side it is (default 0; any chart side of the side of the sheet, as for
    /// attach).
    #[serde(default)]
    pub chart: Option<usize>,
}

/// Choose which face an attached edge with two faces beside it continues.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ContinueParams {
    /// The T-spline Surface feature, by id or name.
    pub feature: IdOrName,
    /// The attached side whose chain holds the edge.
    #[schemars(schema_with = "side_schema")]
    pub side: String,
    /// The chart whose side it is (default 0; any chart side of the side of the sheet, as for
    /// attach).
    #[serde(default)]
    pub chart: Option<usize>,
    /// A world point near the edge: the chain edge whose widget is nearest it.
    pub edge: Point3,
    /// A world point near the face to continue: of the edge's two faces, the nearer one. Null (or
    /// left out) clears the pin, and the edge continues the face chosen for it automatically.
    #[serde(default)]
    pub face: Option<Point3>,
}

/// Give one edge of an attached side's chain its own continuity (per-edge orders), or change how a
/// fill or a replacement meets an edge, a side's edges, or all of them.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct EdgeOrderParams {
    /// The T-spline Surface feature, by id or name.
    pub feature: IdOrName,
    /// The attached side whose chain holds the edge. On a fill or a replacement, given without
    /// `edge`, every edge along that side changes; left out with `edge`, all of them do.
    #[serde(default)]
    #[schemars(schema_with = "optional_side_schema")]
    pub side: Option<String>,
    /// The chart whose side it is (default 0; any chart side of the side of the sheet, as for
    /// attach).
    #[serde(default)]
    pub chart: Option<usize>,
    /// A world point on the edge (mm): an edge of the side's chain, as the net's `chain_edges`
    /// lists them. Only a fill or a replacement may leave it out.
    #[serde(default)]
    pub edge: Option<Point3>,
    /// How the side meets the faces beside that edge. The side's own order takes the edge's own
    /// order away, so it follows the side's again.
    #[schemars(schema_with = "order_or_face_schema")]
    pub order: String,
}

/// A grid square of the cage.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TsplineSquare {
    /// The parameter point at its middle, `[s, t]` in its chart's parameters: what
    /// `surface.tspline.split` and `merge` take, as `{chart, at}`.
    pub at: [f64; 2],
    /// The surface's point there, in world coordinates (mm).
    pub point: [f64; 3],
    /// Its outline, as indices into the net's `points` in order round it.
    pub outline: Vec<usize>,
    /// The chart it is in: 0 unless the cage has several.
    pub chart: usize,
    /// The star point in whose rings it lies (the lowest, when several), as an index into the
    /// net's `points`: a square of a cluster, which `surface.tspline.split` and `merge` split and
    /// merge as the cluster's rings. Null elsewhere.
    pub star: Option<usize>,
}

/// A star point of the cage: an inner corner where 3, or 5 and more, charts meet.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TsplineStar {
    /// Its index into the net's `points`.
    pub point: usize,
    /// The number of charts round it: the cage lines that leave it.
    pub valence: usize,
}

/// A side of the sheet as attach names it and saves it: a run of chart sides between two corners
/// of the sheet, by its lowest chart and that chart's side.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TsplineSheetSide {
    /// The run's lowest chart: 0 on a cage of one chart.
    pub chart: usize,
    /// Its side there: s0, s1, t0 or t1.
    pub side: String,
}

/// A side of the sheet: a chart side not joined to another.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TsplineSide {
    /// The chart.
    pub chart: usize,
    /// Its side: s0, s1, t0 or t1.
    pub side: String,
    /// The side of the sheet it lies on, as attach names it: chart sides with the same `run` are
    /// one side of the sheet, attached as one. On a cage of one chart, its own chart and side.
    /// Null for a side that does not attach yet (a loop round a ring of charts).
    pub run: Option<TsplineSheetSide>,
    /// The cage points along it, its parameter rising, as indices into the net's `points`.
    pub points: Vec<usize>,
}

/// A T-spline Surface's control net, in world coordinates.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TsplineNet {
    /// The feature's id.
    pub feature: u64,
    /// The degrees along s and t.
    pub degree: [usize; 2],
    /// The control points (mm), in the order the saved feature keeps them. With a side attached,
    /// where the sheet shown has them: fitted to the chains as they are now.
    pub points: Vec<[f64; 3]>,
    /// The indices of the frame points: hidden control points beyond the cage's edge, which
    /// follow the edge points as their mirror images. Picks never take them.
    pub frame: Vec<usize>,
    /// The cage's lines, as pairs of indices into `points`.
    pub lines: Vec<[usize; 2]>,
    /// The grid squares of the cage.
    pub squares: Vec<TsplineSquare>,
    /// The star points of the cage: none unless it has several charts.
    pub stars: Vec<TsplineStar>,
    /// The sides of the sheet, chart by chart in the order s0, s1, t0, t1: a cage of one chart has
    /// its four.
    pub sides: Vec<TsplineSide>,
    /// Whether each control point is locked: set by an attached side, so a move or a weight change
    /// may not take it.
    pub locked: Vec<bool>,
    /// Each control point's weight, in the order of `points`, frame points included: 1 leaves the
    /// surface as the points alone shape it, more pulls it towards the point, less loosens it.
    pub weights: Vec<f64>,
    /// The attached sides; for a fill or a replacement every side, each at the highest order of its
    /// edges (`chain_edges` gives each edge's).
    pub attached: Vec<TsplineAttached>,
    /// One widget per attached edge with two faces beside it, at G1 and G2: the face it continues.
    /// Empty when the sheet does not build.
    pub flips: Vec<TsplineFlip>,
    /// Every edge of the attached sides' chains of edges, once each, with the order the side meets
    /// it at: its own (`own`, set with `surface.tspline.edge_order`), else the side's. None for
    /// sides along sketch curves.
    pub chain_edges: Vec<TsplineChainEdge>,
    /// The bodies a side may attach to: those in the model just before this feature in the
    /// timeline, which is what the sheet is built from (a body made after it is not there yet).
    /// Mesh bodies, which have no exact edges, are left out.
    pub attachable: Vec<String>,
    /// The sketches whose curves a side may attach to, by feature id: those in the model just
    /// before this feature in the timeline (a sketch made after it is not there yet).
    pub attachable_sketches: Vec<u64>,
    /// Each attached side's continuity band, the sides at Tangent or Curvature: how far its change
    /// of tangent reaches, and a thin band's width, tightest radius and inner edge as built.
    pub bands: Vec<TsplineBand>,
    /// A fill's layout as built (its corners and split points, for the editor's markers); null for
    /// a sheet that is not a fill, and where the fill does not build.
    pub fill_layout: Option<TsplineFillLayout>,
    /// How a fill or a replacement meets its edges, as saved: what `surface.tspline.edge_order`
    /// changes on it. Null for any other sheet.
    pub fill_continuity: Option<TsplineFillContinuity>,
    /// A fill's marks on its rim, as saved: what `surface.tspline.mark` changes. Empty for a sheet
    /// that is not a fill.
    pub fill_marks: Vec<TsplineFillMark>,
    /// A fill's rim edges in the model before it, each as points on its exact curve from its start
    /// to its end in world coordinates (mm), close enough that the chords between them stay within
    /// 0.01 mm of the edge: where the editor puts and drags marks (`surface.tspline.mark` places
    /// each on its exact edge). Empty for a sheet that is not a fill; an edge no longer found is
    /// left out.
    pub fill_rim: Vec<Vec<[f64; 3]>>,
}

/// How a fill or a replacement meets the edges it was made on, as saved.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TsplineFillContinuity {
    /// What it was made on: `opening` or `face`.
    pub of: String,
    /// The order of every edge without its own (`chain_edges[].own`): g0, g1, g2, or `as_face` for a
    /// replacement that meets each edge as the old face did.
    pub order: String,
}

/// A mark on a fill's rim, as the net lists it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TsplineFillMark {
    /// Where it is, in world coordinates (mm).
    pub at: [f64; 3],
    /// What it makes of its place: corner or straight.
    #[serde(rename = "as")]
    pub class: String,
}

/// An attached side's continuity band, as the net lists it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TsplineBand {
    /// The chart of the side's name, as `attached` names it.
    pub chart: usize,
    /// The side, of that chart.
    pub side: String,
    /// The fraction of the first cell of the thin band asked for (surface.tspline.band); null for
    /// Spread (the cage's own reach), which a side takes unless a thin band is asked for.
    pub fraction: Option<f64>,
    /// A thin band's least and most width as built, from the side to its inner edge (mm); null for
    /// Spread, where the grid has no room for the band (the side is then built Spread), and where the
    /// sheet does not build.
    pub width_mm: Option<[f64; 2]>,
    /// A thin band's tightest radius as built (mm); null where it is flat, and where `width_mm`
    /// is null.
    pub radius_mm: Option<f64>,
    /// A thin band's inner edge on the sheet, in world coordinates (mm), along the side: the strip
    /// lies between it and the side. Empty where `width_mm` is null.
    pub inner: Vec<[f64; 3]>,
}

/// The words a band is given by.
fn band_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"description": "A thin band's fraction of the first cell, 0.1 to 0.5; or \"spread\", the cage's own reach.",
        "anyOf": [{"type": "number", "minimum": 0.1, "maximum": 0.5}, {"type": "string", "enum": ["spread"]}]})
}

/// Give an attached side its own continuity band.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct BandParams {
    /// The T-spline Surface feature, by id or name.
    pub feature: IdOrName,
    /// The attached side, at g1 or g2.
    #[schemars(schema_with = "side_schema")]
    pub side: String,
    /// The chart whose side it is (default 0; any chart side of the side of the sheet, as for
    /// attach).
    #[serde(default)]
    pub chart: Option<usize>,
    /// The band: a fraction of the first cell, or `"spread"`.
    #[schemars(schema_with = "band_schema")]
    pub band: serde_json::Value,
}

/// An attached side of the cage.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TsplineAttached {
    /// The chart of the side's name: its run's lowest chart, 0 on a cage of one chart.
    pub chart: usize,
    /// The side, of that chart: s0, s1, t0 or t1.
    pub side: String,
    /// How it meets its chain: g0, g1 or g2.
    pub order: String,
    /// What it runs along: `edges` (a body's) or `curves` (sketch curves, at g0 only).
    pub to: String,
}

/// An edge of an attached side's chain of edges.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TsplineChainEdge {
    /// The chart of the name of the side whose chain holds the edge, as `attached` names it.
    pub chart: usize,
    /// The side whose chain holds the edge, of that chart.
    pub side: String,
    /// The middle of the edge, in world coordinates (mm): what `surface.tspline.edge_order` takes
    /// as `edge`.
    pub at: [f64; 3],
    /// How the side meets the faces beside the edge: g0, g1 or g2.
    pub order: String,
    /// Whether the edge has its own order, not the side's: the side is eased from one order to
    /// the next over about one cage square past the vertex between them.
    pub own: bool,
}

/// The face an attached edge with two faces continues, for the cage editor's flip widget.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TsplineFlip {
    /// The chart of the name of the side whose chain holds the edge, as `attached` names it.
    pub chart: usize,
    /// The side whose chain holds the edge, of that chart.
    pub side: String,
    /// The middle of the edge, in world coordinates (mm): where the widget sits.
    pub at: [f64; 3],
    /// The unit direction from `at` into the face continued, in world coordinates.
    pub into: [f64; 3],
    /// A point on the face continued and one on the other face, in world coordinates (mm): what
    /// `surface.tspline.continue` takes as `face` to keep or flip it.
    pub faces: [[f64; 3]; 2],
    /// Whether the choice is pinned rather than automatic.
    pub pinned: bool,
}

/// What a T-spline edit did.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TsplineEdited {
    /// The edited feature's id.
    pub feature: u64,
    /// The edited feature's name.
    pub edited: String,
    /// The control points the surface has now.
    pub points: usize,
    /// The grid lines it has now along s and t (chart 0's, when the cage has several charts).
    pub lines: [usize; 2],
    /// The grid lines added to close the cage to analysis-suitability before an attached side's
    /// rule refined it: their points sit by the split rule, so the sheet moved slightly there.
    /// Left out when none was added.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub closed: Vec<TsplineClosedLine>,
    /// The star points whose rings a split split, because a square it was asked for lay in them, or
    /// the closure split first, because a line it carried would have crossed them: once per ring
    /// split, as indices into the net's `points` after the edit. Left out when none was.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub round_star: Vec<usize>,
    /// The side attach, detach or continue named, as it is saved: the side of the sheet, by its
    /// run's lowest chart (the seam's own name). Left out for other edits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub side: Option<TsplineSheetSide>,
    /// After a change of how a fill or a replacement meets its edges: how many of the control
    /// points you had shaped no longer stand where they did, now set by the edges or by a grid line
    /// the new order added beside them. Left out for other edits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refitted: Option<usize>,
}

/// A grid line added to close the cage to analysis-suitability.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TsplineClosedLine {
    /// The chart it is in.
    pub chart: usize,
    /// The parameter it runs along: `s` for a line of constant t (a row), `t` for a column.
    pub along: String,
    /// The value of the other parameter on it.
    pub at: f64,
    /// Where it runs, `[from, to]` along it.
    pub range: [f64; 2],
}

/// An edge of a fill's rim with its own continuity.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FillEdgeOrder {
    /// A world point on the edge (mm): one of the rim's edges.
    pub edge: Point3,
    /// How the fill meets the faces beside that edge alone.
    #[schemars(schema_with = "order_schema")]
    pub order: String,
}

/// Fill an opening with a T-spline Surface.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct FillParams {
    /// World points on the edges round the opening, one or more per edge, in any order: each picks
    /// the edge it lies on, kept by its persistent name. The edges must close loops round one
    /// opening of one body (open edges of a sheet, or a solid's edges round a pocket or a hole):
    /// its rim and any holes in it, told apart by how the loops nest.
    #[schemars(length(min = 1, max = MAX_CHAIN_PICKS))]
    pub edges: Vec<Point3>,
    /// The body whose edges they are (default: the body with an edge at the points).
    #[serde(default)]
    pub body: Option<String>,
    /// How the fill meets the faces beside the rim (default g1, tangent; g0 for a linear cage).
    #[serde(default)]
    #[schemars(schema_with = "optional_order_schema")]
    pub order: Option<String>,
    /// Edges of the rim with their own continuity; the fill eases from one to the next over about
    /// one cage square.
    #[serde(default)]
    #[schemars(length(max = MAX_CHAIN_PICKS))]
    pub orders: Option<Vec<FillEdgeOrder>>,
    /// Marks on the rim's edges, each made a vertex of the layout: `corner` (a corner of the layout;
    /// where the rim runs on smoothly, a turn of the grid: four on a round hole give a symmetric
    /// O-grid) or `straight` (a corner of the rim made straight).
    #[serde(default)]
    #[schemars(length(max = MAX_CHAIN_PICKS))]
    pub corners: Option<Vec<FillCorner>>,
    /// The cage squares along each side of a region, 2 to 16 (default 2): more follow the rim
    /// more closely and give more points to shape. The layout may raise it where it needs more.
    #[serde(default)]
    #[schemars(range(min = 2, max = 16))]
    pub spans: Option<usize>,
    /// The cage's degree: 3 (default, smooth) or 1 (flat squares, touch only).
    #[serde(default)]
    pub degree: Option<usize>,
    /// Sew the fill into the body (default true): a lid on a solid's pocket fills the pocket. False
    /// keeps the fill a body of its own.
    #[serde(default)]
    pub join: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Sew a fill into its body, or take it out again.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct JoinParams {
    /// The T-spline Surface feature, by id or name: a fill.
    pub feature: IdOrName,
    /// True sews the fill into the body of its rim; false keeps it a body of its own.
    pub join: bool,
}

/// A star point of a fill's cage.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TsplineFillStar {
    /// The control point's place, in world coordinates (mm).
    pub at: [f64; 3],
    /// The number of regions round it.
    pub valence: usize,
}

/// A corner of the rim where the walls lean so the fill only touches right at the corner.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TsplineFillHold {
    /// The corner, in world coordinates (mm).
    pub at: [f64; 3],
    /// What holds at the corner point itself: g0, g1 or g2. The fill's order holds from the
    /// corner's cage square on.
    pub holds: String,
}

/// How a fill laid its cage out.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TsplineFillLayout {
    /// The kind of layout: `o_grid` (no corner), `corner_ring` (one), `lens` (two), `one_chart`
    /// (four), `fan` (so many corners round one star point), `cut` (cut into pieces), `ring` (a
    /// ring of regions round one hole) or `pieces` (two pieces round more holes).
    pub family: String,
    /// The cage's regions (charts).
    pub charts: usize,
    /// The star points, where 3, or 5 and more, regions meet.
    pub stars: Vec<TsplineFillStar>,
    /// The rim's corners, in world coordinates (mm), in loop order.
    pub corners: Vec<[f64; 3]>,
    /// The number of split points: where two regions meet on the rim.
    pub splits: usize,
    /// The split points that lie on a vertex of the rim, in world coordinates (mm).
    pub split_vertices: Vec<[f64; 3]>,
    /// Every split point, a turn a mark made among them, in world coordinates (mm), in loop order.
    pub split_points: Vec<[f64; 3]>,
    /// The rim's reflex vertices passed inside a region's side, in world coordinates (mm).
    pub passed_reflex: Vec<[f64; 3]>,
    /// The corners where the fill only touches right at the corner.
    pub degenerate_corners: Vec<TsplineFillHold>,
}

/// How a side of a fill meets the rim.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TsplineFillSeam {
    /// The chart of the side's name.
    pub chart: usize,
    /// The side, of that chart: s0, s1, t0 or t1.
    pub side: String,
    /// Whether every edge is met exactly at its order; otherwise the values below are measured.
    pub exact: bool,
    /// The largest gap measured between the fill and the rim (mm).
    pub gap: f64,
    /// The largest angle measured between the normals across the rim, in degrees.
    pub angle_deg: f64,
}

/// What `surface.tspline.fill` returns: [`FeatureResult`]'s fields, plus the layout and how each
/// side meets the rim.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TsplineFillResult {
    #[serde(flatten)]
    pub feature: FeatureResult,
    /// How the cage was laid out.
    pub layout: TsplineFillLayout,
    /// How each side of the fill meets the rim.
    pub seams: Vec<TsplineFillSeam>,
}

/// Replace a face with a T-spline Surface.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ReplaceParams {
    /// A world point on the face to replace (mm): the face it lies on, kept by its persistent name.
    pub face: Point3,
    /// The body whose face it is (default: the body with a face at the point).
    #[serde(default)]
    pub body: Option<String>,
    /// How the new surface meets the faces beside every edge (default: as the old face did,
    /// tangent where it met its neighbour smoothly, touching elsewhere; g0 for a linear cage).
    #[serde(default)]
    #[schemars(schema_with = "optional_order_schema")]
    pub order: Option<String>,
    /// Edges of the face with their own continuity.
    #[serde(default)]
    #[schemars(length(max = MAX_CHAIN_PICKS))]
    pub orders: Option<Vec<FillEdgeOrder>>,
    /// The cage squares along each side of a region, 2 to 16 (default 4): more follow the old face
    /// more closely.
    #[serde(default)]
    #[schemars(range(min = 2, max = 16))]
    pub spans: Option<usize>,
    /// The cage's degree: 3 (default, smooth) or 1 (flat squares, touch only).
    #[serde(default)]
    pub degree: Option<usize>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// How closely a replacing surface follows the old face: the distance from the new surface to its
/// foot on the old face, measured at stations.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TsplineReplaceFit {
    /// The largest distance measured (mm).
    pub worst: f64,
    /// The mean distance measured (mm).
    pub mean: f64,
    /// The stations measured.
    pub stations: usize,
    /// The stations left out: where the face's parameters fold, or the foot is not settled or off
    /// the face.
    pub left_out: usize,
    /// The worst distance in the design's unit, as the panel shows it.
    pub text: String,
}

/// What `surface.tspline.replace` returns: `surface.tspline.fill`'s reply ([`TsplineFillResult`]),
/// plus the fit.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TsplineReplaceResult {
    #[serde(flatten)]
    pub fill: TsplineFillResult,
    /// How closely the new surface follows the old face.
    pub fit: TsplineReplaceFit,
}

/// The words a rim mark is given by.
fn mark_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "string", "enum": ["corner", "straight"],
        "description": "corner: a corner of the layout there (where the rim runs on smoothly, a turn of the grid, a split point there); straight: a corner of the rim made straight."})
}

/// The words a mark command takes: a mark's, or `none` to take one away.
fn mark_or_none_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "string", "enum": ["corner", "straight", "none"],
        "description": "corner: a corner of the layout there (where the rim runs on smoothly, a turn of the grid); straight: a corner of the rim made straight; none: the mark there taken away."})
}

/// A mark on a fill's rim.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FillCorner {
    /// A world point on a rim edge (mm): the mark goes at the edge's point nearest it.
    pub at: Point3,
    /// What the mark makes of its place.
    #[serde(rename = "as")]
    #[schemars(schema_with = "mark_schema")]
    pub class: String,
}

/// Add, change or take away a mark on a fill's rim.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MarkParams {
    /// The T-spline Surface feature, by id or name: a fill.
    pub feature: IdOrName,
    /// A world point on a rim edge (mm): the mark there, or where a new one goes.
    pub at: Point3,
    /// What the mark makes of its place, or `none` to take it away.
    #[serde(rename = "as")]
    #[schemars(schema_with = "mark_or_none_schema")]
    pub class: String,
    /// A world point on a rim edge (mm) to move the mark at `at` to, as one edit: `as` is what it
    /// makes of its new place. Where `at` has no mark (a turn or corner the layout chose), a new
    /// mark goes at `to`. Left out, the mark stays at `at`.
    #[serde(default)]
    pub to: Option<Point3>,
}
