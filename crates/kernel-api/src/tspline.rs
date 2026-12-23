//! T-splines ([`TSplines`]): a sheet shaped by a cage of control points on a T-mesh, whose squares
//! split and merge one at a time. The interface owns the T-spline's plain form ([`TSplineDef`]: the
//! knot values of its grid lines, the runs of grid edges on them, one control point and weight per
//! grid vertex), so the application saves and edits a T-spline without naming a kernel's T-spline
//! type. The cage maths and the sheet are the kernel's. A kernel without T-splines refuses every
//! call with [`TSplineError::Unsupported`].
//!
//! A cage may be several charts, rectangles of grid lines glued side to side ([`TSplineDef::charts`],
//! [`TSplineDef::joins`]): chart 0 is the definition's own grid,
//! and its control points are listed once for the whole sheet.

use cad_values::Vec3;

use crate::Backend;
use crate::continuity::Continuity;
use crate::record::brep;

/// The most charts a T-spline's cage may have: the kernel's own limit (solidcore's, from its open
/// maths crate), which every kernel refuses past.
pub const MAX_CHARTS: usize = solidcore_nurbs::tspline::MAX_CHARTS;
/// The most charts round one star point (its valence): the kernel's own limit, as [`MAX_CHARTS`].
pub const MAX_VALENCE: usize = solidcore_nurbs::tspline::MAX_VALENCE;
/// The most control points a cage may have: the kernel's own limit, which a polygon start
/// ([`TSplines::tspline_polygon_cage`]) and the ring splits of an edit are held to.
pub const MAX_POINTS: usize = solidcore_nurbs::tspline::MAX_POINTS;
/// The least weight an edit may give a cage point, the hidden frame points included: the kernel's
/// own limit ([`TSplines::tspline_weighted`]): the range is 1/8 to 8.
pub const MIN_WEIGHT: f64 = solidcore_nurbs::tspline::MIN_WEIGHT;
/// The greatest weight an edit may give a cage point, the hidden frame points included, as
/// [`MIN_WEIGHT`].
pub const MAX_WEIGHT: f64 = solidcore_nurbs::tspline::MAX_WEIGHT;

/// The least thin band's fraction of the first cell ([`TBand::Thin`]): the kernel's own limit.
pub const BAND_LEAST: f64 = solidcore_nurbs::tspline::attach::BAND_LEAST;
/// The most thin band's fraction of the first cell, as [`BAND_LEAST`].
pub const BAND_MOST: f64 = solidcore_nurbs::tspline::attach::BAND_MOST;

/// How far an attached side's change of tangent (and curvature) reaches into the sheet
/// ([`TTie::band`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TBand {
    /// The cage's own reach: about two cells in from the side at G1, three at G2.
    Spread,
    /// A thin band of this fraction of the first cell, [`BAND_LEAST`] to [`BAND_MOST`]: outside it
    /// the sheet is the saved cage's shape. Its lines must pass outside every star point's rings;
    /// where the grid leaves them no room the side is built Spread ([`TSeam::band`] is then none).
    Thin(f64),
}

/// A side's thin band as built ([`TSeam::band`]): measured, never judged.
#[derive(Clone, Debug, PartialEq)]
pub struct TBandSeam {
    /// The band's fraction of the first cell.
    pub fraction: f64,
    /// The least and the most width of the band, from the side to its inner edge, measured along
    /// the side.
    pub width: [f64; 2],
    /// The least principal radius over the band's faces; `None` where the band is flat.
    pub radius: Option<f64>,
    /// The band's inner edge on the sheet, along the side: the strip to draw lies between it and the
    /// side.
    pub inner: Vec<Vec3>,
}

/// The rounded corners a fill bends tighter than along one side ([`TSeam::tight_corners`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TTightCorners {
    /// How many there are.
    pub count: usize,
    /// The middle of the one the sheet bends tightest beside.
    pub at: Vec3,
    /// That corner's own radius.
    pub radius: f64,
    /// The sheet's least principal radius beside it, measured at stations.
    pub bend: f64,
}

/// A run of grid edges on one grid line, by line indices ([`TSplineDef::runs`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TRun {
    /// Edges on column `i` (constant s) from row `j0` to row `j1`.
    Column {
        /// The column.
        i: usize,
        /// The first row.
        j0: usize,
        /// The last row.
        j1: usize,
    },
    /// Edges on row `j` (constant t) from column `i0` to column `i1`.
    Row {
        /// The row.
        j: usize,
        /// The first column.
        i0: usize,
        /// The last column.
        i1: usize,
    },
}

/// A T-spline in plain values: what a kernel builds one from, and what it gives back after an edit.
/// `s`, `t` and `runs` are chart 0's; a cage of one chart has no `charts` and no `joins`.
#[derive(Clone, Debug, PartialEq)]
pub struct TSplineDef {
    /// The degrees along s and t (odd).
    pub degree: [usize; 2],
    /// The knot values of chart 0's columns, ascending.
    pub s: Vec<f64>,
    /// The knot values of chart 0's rows, ascending.
    pub t: Vec<f64>,
    /// Chart 0's grid edges present, as runs along lines (the outer rectangle among them). A kernel
    /// gives back the maximal runs, columns first (each column from s's first line, its runs in
    /// order), then rows.
    pub runs: Vec<TRun>,
    /// One control point per point of the cage, in the order the points first appear: chart 0's
    /// grid vertices in its T-mesh's vertex order (row by row), then each further chart's not
    /// listed yet (a point on a join is one point, listed once). For one chart, one per grid vertex.
    pub points: Vec<Vec3>,
    /// One positive weight per control point.
    pub weights: Vec<f64>,
    /// The charts after the first: chart `k + 1` is `charts[k]`. Empty for a cage of one chart.
    pub charts: Vec<TChart>,
    /// The joins gluing the charts' sides. Empty for a cage of one chart.
    pub joins: Vec<TJoin>,
}

/// A chart of a T-spline's cage after the first ([`TSplineDef::charts`]): a rectangle of grid lines
/// of its own. A knot value is `None` where it is carried from a lower chart through a join (the
/// kernel derives it, and gives it back as `None`); each chart keeps its first line's value each
/// way.
#[derive(Clone, Debug, PartialEq)]
pub struct TChart {
    /// The knot values of its columns, ascending where given.
    pub s: Vec<Option<f64>>,
    /// The knot values of its rows, ascending where given.
    pub t: Vec<Option<f64>>,
    /// Its grid edges present, as [`TSplineDef::runs`] are.
    pub runs: Vec<TRun>,
}

/// A join ([`TSplineDef::joins`]): chart `a.0`'s whole side `a.1` glued to chart `b.0`'s whole side
/// `b.1`, chart 0 being the definition's own grid. The lines crossing one side are the lines
/// crossing the other, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TJoin {
    /// One chart and its side.
    pub a: (usize, TSide),
    /// The other chart and its side.
    pub b: (usize, TSide),
}

/// A square of a T-spline's cage ([`TSplines::tspline_cage_squares`]).
#[derive(Clone, Debug, PartialEq)]
pub struct CageSquare {
    /// The parameter point at its middle, in its chart's parameters: what [`TSplines::tspline_split`]
    /// and [`TSplines::tspline_merge`] take with [`CageSquare::chart`].
    pub at: [f64; 2],
    /// The surface's point there.
    pub point: Vec3,
    /// Its outline as control point indices, in order round it (its corners and any T-junction
    /// points on its sides).
    pub outline: Vec<usize>,
    /// The chart it is in: 0 for a cage of one chart.
    pub chart: usize,
    /// The star point in whose rings it lies (the lowest, when several), as a control point index:
    /// a square of a cluster, which splits and merges as its cluster's rings. `None` elsewhere.
    pub star: Option<usize>,
}

/// A star point of a cage ([`TSplines::tspline_stars`]): an inner corner where 3, or 5 and more,
/// charts meet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TStar {
    /// Its control point index.
    pub point: usize,
    /// The number of charts round it: the cage lines that leave it.
    pub valence: usize,
    /// What a result should say about it, in the kernel's words: set where the ring round it is
    /// degenerate, so its tangent plane is not certified.
    pub note: Option<String>,
}

/// A side of the sheet ([`TSplines::tspline_sides`]): a chart side that is not joined to another,
/// with the control points on its edge row in order along it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TSheetSide {
    /// The chart.
    pub chart: usize,
    /// Its side.
    pub side: TSide,
    /// The side of the sheet it lies on, as an attachment names it ([`TSplines::tspline_sheet_run`]):
    /// the run of chart sides between two corners of the sheet, named by its lowest chart's side.
    /// Chart sides with the same `run` are one side of the sheet; on a cage of one chart each side
    /// is its own, `(0, side)`. `None` for a side that cannot be attached (a loop round a ring of
    /// charts, which has no corner).
    pub run: Option<(usize, TSide)>,
    /// The control point indices along the side, its parameter rising.
    pub points: Vec<usize>,
}

/// A side of a T-spline's parameter rectangle: `S0` is s's first line, `S1` its last, `T0` and `T1`
/// the same for t.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TSide {
    /// s = s's first line.
    S0,
    /// s = s's last line.
    S1,
    /// t = t's first line.
    T0,
    /// t = t's last line.
    T1,
}

/// A side of a T-spline tied to a chain of edges of another body, or to sketch curves
/// ([`TSplines::tspline_attached_sheet`]).
#[derive(Clone, Debug)]
pub struct TTie<'a, F> {
    /// The side tied.
    pub side: TSide,
    /// The chart whose side it is: 0 for a cage of one chart. On a cage of several charts, any
    /// chart side of the sheet's side names the whole of it ([`TSplines::tspline_sheet_run`]).
    pub chart: usize,
    /// How it meets the faces beside the chain: G0, G1 or G2 (G0 only for curves).
    pub order: Continuity,
    /// What the side runs along.
    pub chain: TChain<'a, F>,
    /// How far its change of tangent reaches ([`TBand`]). A thin band at Touch is none.
    pub band: TBand,
}

/// What a tied side runs along ([`TTie::chain`]): a chain of a body's edges, or sketch curves.
#[derive(Clone, Debug)]
pub enum TChain<'a, F> {
    /// A chain of edges of another body.
    Edges {
        /// The body whose edges the side meets.
        target: &'a F,
        /// Points on the chain's edges, one or more per edge, found as the nearest edges as Patch's
        /// are.
        edges: Vec<Vec3>,
        /// Edges with two faces whose continued face is pinned: a point on the edge and a point on
        /// the face to continue. Edges not listed continue the face the cage points away from.
        pins: Vec<(Vec3, Vec3)>,
        /// Edges of the chain with their own order (per-edge orders): an index into `edges`, the
        /// pick whose edge it is (found as the chain finds it), and how the side meets the faces
        /// beside that edge. Edges not listed take the tie's order; an index past `edges`, and two
        /// orders on one edge, are refused. The side is eased from one order to the next over
        /// about one cage square, ending on a cage line, so the two meet smoothly (C2).
        orders: Vec<(usize, Continuity)>,
    },
    /// Sketch curves, planar or 3D, in any order and either way round, put end to end by the
    /// kernel. A curve has no faces beside it, so the side meets them at G0 only.
    Curves(Vec<TCurve>),
}

/// A picked sketch curve a side runs along ([`TChain::Curves`]).
#[derive(Clone, Debug, PartialEq)]
pub struct TCurve {
    /// How a refusal names it, such as "curve `s2` of Sketch1".
    pub label: String,
    /// Its exact pieces in order along it, each a record curve on its interval, each running on
    /// from where the one before ends.
    pub pieces: Vec<(brep::Curve, [f64; 2])>,
}

/// `s` with its first letter in capitals: a [`TCurve::label`] (or a side's name) that starts a
/// sentence of a refusal, worded the same by the kernel and by the document.
#[must_use]
pub fn sentence(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// A change of picked cage points' weights ([`TSplines::tspline_weighted`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TWeightChange<'a> {
    /// Every picked point's weight times this factor (positive, finite).
    By(f64),
    /// Each picked point's new weight, one per pick in order (positive, finite).
    To(&'a [f64]),
}

/// A cage's weights after a change ([`TSplines::tspline_weighted`]).
#[derive(Clone, Debug, PartialEq)]
pub struct TReweighted {
    /// Every control point's weight, in point order: the picked points' new ones, the hidden frame
    /// points' after their share, every other as it was.
    pub weights: Vec<f64>,
    /// The hidden frame points that took a share, each with its new place: a frame point's weight
    /// and place change together so the sheet's edge follows its edge points. Every other point
    /// keeps its place.
    pub moved: Vec<(usize, Vec3)>,
}

/// The factors picked cage points' weights may be scaled by ([`TSplines::tspline_weight_range`]):
/// every factor from `min` to `max` keeps every weight the change gives within [`MIN_WEIGHT`] to
/// [`MAX_WEIGHT`] and the sheet's star faces well formed. `0 < min <= 1 <= max`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TWeightRange {
    /// The smallest safe factor.
    pub min: f64,
    /// The largest safe factor.
    pub max: f64,
}

/// How an attached side meets its chain, as measured at stations ([`TAttached::seams`]).
#[derive(Clone, Debug, PartialEq)]
pub struct TSeam {
    /// The chart of the side's name: the lowest chart of the sheet's side it ties
    /// ([`TSplines::tspline_sheet_run`]), 0 on a cage of one chart.
    pub chart: usize,
    /// The side, of that chart.
    pub side: TSide,
    /// Whether every edge of the chain is met exactly at the order asked (the neighbour's own
    /// field); otherwise the order holds at the stations and the worst values below are measured.
    pub exact: bool,
    /// The largest gap measured between the sheet and the chain.
    pub gap: f64,
    /// The largest angle measured between the normals across the chain, radians, outside the
    /// eases where the order changes from one edge to the next (those are `ease_angle`).
    pub angle: f64,
    /// The largest jump measured of the normal curvature across the chain, outside the eases.
    pub curvature: f64,
    /// Where edges of the chain have their own orders ([`TChain::Edges`]'s `orders`), the
    /// largest angle between the normals measured inside the eases between them, radians: each
    /// edge's own order holds from its ease's far end on. 0 on a side of one order.
    pub ease_angle: f64,
    /// The largest jump of the normal curvature measured inside the eases, as `ease_angle`.
    pub ease_curvature: f64,
    /// Where the side runs across a join of two charts (a cage of several charts): the largest
    /// difference of the two charts' strips where they meet, before the kernel made them one, when
    /// it is past the sheet's tolerance (`exact` is then false); 0 within it, and on a side with no
    /// join.
    pub join_mismatch: f64,
    /// At how many lines of the grid the sheet's points beside the side lie back over the faces it is
    /// attached to, and at how many it was read: there the sheet leaves the faces as its order asks and
    /// turns back sharply, so it folds or nearly does. `[0, _]` where it leaves them everywhere.
    pub turned_back: [usize; 2],
    /// A fill's rounded corners along the side that lie inside one square of its grid and beside which
    /// the sheet bends tighter than the corner itself; `None` where there is none, and on an attached
    /// or replacing sheet, where it is not asked.
    pub tight_corners: Option<TTightCorners>,
    /// The side's thin band as built: its width and tightest radius, and its inner edge. `None` for
    /// a Spread side, one at Touch, and one whose thin band does not fit the grid (built Spread).
    pub band: Option<TBandSeam>,
}

/// The face an attached edge with two faces continues, for the cage editor's flip widget.
#[derive(Clone, Debug, PartialEq)]
pub struct TFlip {
    /// The chart of the name of the side whose chain holds the edge ([`TSeam::chart`]).
    pub chart: usize,
    /// The side whose chain holds the edge, of that chart.
    pub side: TSide,
    /// The middle of the edge: where the widget sits, and the edge point a pin names.
    pub at: Vec3,
    /// The unit direction from `at` into the face continued (in its tangent plane, across the edge).
    pub into: Vec3,
    /// A point on the face continued, and one on the other face: what a pin names.
    pub faces: [Vec3; 2],
    /// Whether the choice is pinned rather than automatic.
    pub pinned: bool,
}

/// A T-spline sheet with its attached sides ([`TSplines::tspline_attached_sheet`]).
#[derive(Clone, Debug)]
pub struct TAttached<F> {
    /// The sheet.
    pub form: F,
    /// The cage as fitted: `ts` after the attachment rule, with its locked points moved onto the
    /// chains.
    pub cage: TSplineDef,
    /// Whether each of `cage`'s points is locked by an attachment: the frame and edge rows of every
    /// attached side, and the first inner row of a Spread side at G2 (a thin side's tangent handle).
    pub locked: Vec<bool>,
    /// The cage the sheet is built from: `cage` with the thin bands' lines and its locked rows fitted
    /// at every order (what Detach keeps, so the shape is kept); `cage` itself with no thin band.
    pub banded: TSplineDef,
    /// One per attached side, in the order of the ties.
    pub seams: Vec<TSeam>,
    /// One per attached edge with two faces, at G1 and up.
    pub flips: Vec<TFlip>,
}

/// A parameter direction: along s or along t.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TDir {
    /// Along s: a line of constant t (a row).
    S,
    /// Along t: a line of constant s (a column).
    T,
}

/// A grid line the kernel added to close a cage to analysis-suitability before the attachment rule
/// ([`TRuled::closed`]): in chart `chart`, running `along` at the value `at` of the other parameter,
/// over `range` along it. Its points are placed by the split rule, so the sheet moves slightly there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TAddedLine {
    /// The chart it is in.
    pub chart: usize,
    /// The parameter it runs along.
    pub along: TDir,
    /// The value of the other parameter on it.
    pub at: f64,
    /// Where it runs, along it.
    pub range: [f64; 2],
}

/// A cage's net as its editor reads it ([`TSplines::tspline_net`]): everything about it from one
/// build of the T-spline.
#[derive(Clone, Debug, PartialEq)]
pub struct TNet {
    /// The cage's lines, as [`TSplines::tspline_cage_lines`] gives them.
    pub lines: Vec<[usize; 2]>,
    /// The cage's squares, as [`TSplines::tspline_cage_squares`] gives them.
    pub squares: Vec<CageSquare>,
    /// Whether each control point is a frame point, as [`TSplines::tspline_frame_vertices`] says.
    pub frame: Vec<bool>,
    /// The star points, as [`TSplines::tspline_stars`] gives them.
    pub stars: Vec<TStar>,
    /// The sheet's sides, as [`TSplines::tspline_sides`] gives them.
    pub sides: Vec<TSheetSide>,
}

/// A cage refined for the attachment rule ([`TSplines::tspline_attach_rule`]).
#[derive(Clone, Debug, PartialEq)]
pub struct TRuled {
    /// The cage refined.
    pub cage: TSplineDef,
    /// The lines added first to close the cage to analysis-suitability, in the order they were
    /// added: none when it was suitable already.
    pub closed: Vec<TAddedLine>,
    /// The star points whose rings the closure split first, where a line it carried would have
    /// crossed them: once per ring split, as control point indices of `cage`. None on a cage
    /// without star points.
    pub round_star: Vec<usize>,
}

/// A cage split in four where asked ([`TSplines::tspline_split`]), with what the split did besides
/// its crosses.
#[derive(Clone, Debug, PartialEq)]
pub struct TSplit {
    /// The cage split.
    pub cage: TSplineDef,
    /// The star points whose rings were split, because a square asked for lay in them: once per
    /// ring split, as control point indices of `cage`. None when no square lay in a star point's
    /// rings.
    pub round_star: Vec<usize>,
    /// The lines added to close the cage to analysis-suitability after a ring split, in the order
    /// they were added: their points sit by the split rule. None without a ring split.
    pub closed: Vec<TAddedLine>,
}

/// Which way [`TSplines::tspline_split_in_two`] cuts each picked square: along or across the row
/// the picked squares make. A square's row runs the way its picked neighbours lie (beside it in its
/// chart or across a join), and a square with none runs along its longer pair of sides, measured on
/// the cage. A block (two squares wide or more, an L) is cut one way throughout, by its longer
/// direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TRowCut {
    /// Along the row: a row of squares beside an edge gains one row of points parallel to it.
    Lengthwise,
    /// Across the row: each square cut from one of its long sides to the other.
    Crosswise,
}

/// The spans per region side a Fill takes ([`TFill::spans`]): the kernel may raise them where its
/// layout needs more (an O-grid or a lens takes 3 for a cubic, and a layout with star points 4 where
/// an edge asks G1).
pub const FILL_SPANS: std::ops::RangeInclusive<usize> = 2..=16;

/// An opening to fill ([`TSplines::tspline_fill`]): the closed
/// loops of a body's edges round it, its rim and any holes in it, picked by points on them, laid
/// out as a cage, started smooth inside and met at its edges.
#[derive(Clone, Debug)]
pub struct TFill<'a, F> {
    /// The body the rim's edges are on.
    pub target: &'a F,
    /// Points on the opening's edges, one or more per edge, in any order: each picks the edge
    /// nearest it. The edges must make closed loops round one opening: its rim, and any holes in
    /// it, which the kernel tells apart by how the loops nest.
    pub edges: Vec<Vec3>,
    /// How the fill meets the faces beside every edge not in `orders`: G0, G1 or G2.
    pub order: Continuity,
    /// Edges with their own order: an index into `edges`, the pick whose edge it is, and the order.
    /// An index past `edges`, an edge given two orders, and an edge off the rim are refused.
    pub orders: Vec<(usize, Continuity)>,
    /// The spans per region side, in [`FILL_SPANS`].
    pub spans: usize,
    /// The cage's degree: 3, or 1 (G0 only).
    pub degree: usize,
    /// Sew the fill into `target` (true) or keep it as a body of its own.
    pub join: bool,
    /// A saved fill to build again: its cage and its offsets from the start. `None` for a new fill.
    pub saved: Option<TFillSaved<'a>>,
    /// Marks on the opening's edges, each made a vertex of the layout of its class: a corner (a
    /// turn of the grid where the rim runs on smoothly), or a corner made straight.
    pub marks: Vec<TRimMark>,
}

/// A mark on an edge of an opening to fill ([`TFill::marks`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TRimMark {
    /// A point on the edge: the edge nearest it, the mark at its point nearest it.
    pub at: Vec3,
    /// What the mark makes of its place.
    pub class: TMarkClass,
}

/// What a rim mark makes of its place ([`TRimMark::class`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TMarkClass {
    /// A corner of the layout where the rim turns; where it runs on smoothly, a turn of the grid (a
    /// split point there).
    Corner,
    /// A corner made straight.
    Straight,
}

/// A saved fill ([`TFill::saved`]): the cage as saved, in the targets' coordinates,
/// and one offset per free point of the start on its grid, in point order. Each free point is
/// rebuilt as the start plus its offset, every other point and every weight kept; the locked points
/// are fitted to the rim again.
#[derive(Clone, Copy, Debug)]
pub struct TFillSaved<'a> {
    /// The cage as saved: of the rim's layout (its charts and sides), its grid as the layout made
    /// it or as edits and their rebase ([`TSplines::tspline_fill_rebase`]) left it.
    pub cage: &'a TSplineDef,
    /// One displacement per free point of the start ([`TFilled::free`]), in point order.
    pub offsets: &'a [Vec3],
}

/// The kind of layout a Fill made ([`TFillLayout::family`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TFillFamily {
    /// No corner: a square in the middle with four round it.
    OGrid,
    /// One corner.
    CornerRing,
    /// Two corners.
    Lens,
    /// So many corners round one star point.
    Fan(usize),
    /// Four corners: one chart.
    OneChart,
    /// Cut into so many pieces, each a fan.
    Cut(usize),
    /// One hole: a ring of regions round it.
    Ring,
    /// More holes: two pieces round them, laid out as so many fans.
    Pieces(usize),
}

/// How a Fill laid its cage out ([`TFilled::layout`]), for its reply and the canvas's markers.
/// Points are in the targets' coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct TFillLayout {
    /// The kind of layout.
    pub family: TFillFamily,
    /// The cage's charts, one per region.
    pub charts: usize,
    /// The star points: each control point's place and its valence.
    pub stars: Vec<(Vec3, usize)>,
    /// The rim's corners, in loop order.
    pub corners: Vec<Vec3>,
    /// The split points that lie on a vertex of the rim, in loop order. Split points inside an edge
    /// are counted in `splits` only: the kernel does not give their places.
    pub split_vertices: Vec<Vec3>,
    /// The number of split points.
    pub splits: usize,
    /// Every split point's place, a turn of the grid a mark made among them, in loop order: on a
    /// vertex of the rim its point, inside an edge the edge's point at the layout's place (for
    /// display: a converted conic's is near it).
    pub split_points: Vec<Vec3>,
    /// The reflex vertices of the rim passed inside a region's side.
    pub passed_reflex: Vec<Vec3>,
    /// The corners where the walls lean so the fill only touches right at the corner, with the
    /// order it holds there.
    pub degenerate_corners: Vec<(Vec3, Continuity)>,
    /// The sheet's sides, one per run of the layout, each with the edges it meets.
    pub sides: Vec<TFillSide>,
}

/// A side of a filled or replacing sheet ([`TFillLayout::sides`]): how it meets its edges.
#[derive(Clone, Debug, PartialEq)]
pub struct TFillSide {
    /// The chart of the side's name: its run's lowest chart.
    pub chart: usize,
    /// That chart's side.
    pub side: TSide,
    /// Every chart side it runs along, its own name among them.
    pub parts: Vec<(usize, TSide)>,
    /// The highest order among its edges.
    pub order: Continuity,
    /// The edges it meets, in order along it: each the edge's point at the middle of its interval
    /// and the order it is met at. An edge a mark cuts is listed once per piece.
    pub edges: Vec<(Vec3, Continuity)>,
}

/// A filled opening ([`TSplines::tspline_fill`]).
#[derive(Clone, Debug)]
pub struct TFilled<F> {
    /// With [`TFill::join`], the target with the fill sewn in, its history over the target (the
    /// target's faces kept, the fill's generated, each split rim edge's pieces from it); else the
    /// fill alone, a body of its own.
    pub form: F,
    /// Whether the fill was sewn into the target.
    pub joined: bool,
    /// Whether `form` is a closed solid.
    pub closed: bool,
    /// The cage as fitted: the start (or the saved fill rebuilt) with its locked points on the rim.
    pub cage: TSplineDef,
    /// The start's point for each of `cage`'s points: what the offsets are taken from.
    pub start: Vec<Vec3>,
    /// Whether each of `cage`'s points is free: its offset is saved. The rest are locked by the rim
    /// or hidden frame points.
    pub free: Vec<bool>,
    /// One offset per free point, in point order: zero for a new fill.
    pub offsets: Vec<Vec3>,
    /// Whether each of `cage`'s points is locked by the rim.
    pub locked: Vec<bool>,
    /// How each side of the sheet meets the rim, one per run of the layout.
    pub seams: Vec<TSeam>,
    /// A place where a fill's sheet turns over on itself; `None` where it does nowhere, and on a
    /// replacing sheet, where it is not asked.
    pub turned_over: Option<Vec3>,
    /// With [`TFill::join`], each rim edge the fill split (the target's edge index) with its pieces'
    /// edge indices in `form`, in increasing parameter along the edge.
    pub pieces: Vec<(usize, Vec<usize>)>,
    /// The layout.
    pub layout: TFillLayout,
}

/// A face to replace with a T-spline sheet ([`TSplines::tspline_replace`]): laid out on the face's
/// loops, fitted to the face, met at its edges and sewn back
/// into the body in the face's place.
#[derive(Clone, Debug)]
pub struct TReplace<'a, F> {
    /// The body.
    pub target: &'a F,
    /// The face, by its index among the body's faces.
    pub face: usize,
    /// How the sheet meets the faces beside every edge not in `orders`; `None` as the old face met
    /// them (G1 where it met its neighbour smoothly, G0 elsewhere).
    pub order: Option<Continuity>,
    /// Edges of the face with their own order: each by its index among the body's edges. An edge
    /// the face's loops do not hold, and two orders on one edge, are refused.
    pub orders: Vec<(usize, Continuity)>,
    /// The spans per region side, in [`FILL_SPANS`].
    pub spans: usize,
    /// The cage's degree: 3, or 1.
    pub degree: usize,
    /// A saved replacement to build again: its cage and its offsets from the start (the start and
    /// fit on that cage's grid). `None` for a new one.
    pub saved: Option<TFillSaved<'a>>,
}

/// How closely a replacing sheet follows the old face, in the targets' units (mm):
/// the distance from the sheet to its foot on the old face's surface, measured at stations.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TReplaceFit {
    /// The largest distance measured.
    pub worst: f64,
    /// The mean of the distances measured.
    pub mean: f64,
    /// The stations measured.
    pub stations: usize,
    /// The stations left out: where the face's parameters fold, or the foot is not settled or off
    /// the face.
    pub left_out: usize,
}

/// A face replaced ([`TSplines::tspline_replace`]): the sheet sewn in as a fill joined
/// ([`TFilled`], its history the face gone and the sheet's faces generated), and the fit.
#[derive(Clone, Debug)]
pub struct TReplaced<F> {
    /// The body with the sheet sewn in, its cage, start, offsets and layout.
    pub filled: TFilled<F>,
    /// How closely the sheet follows the old face.
    pub fit: TReplaceFit,
}

/// A fill's cage after an edit of its grid, rebased ([`TSplines::tspline_fill_rebase`]): the
/// absolute points kept, the start solved on the new grid, the offsets taken from it.
#[derive(Clone, Debug, PartialEq)]
pub struct TFillRebased {
    /// The edited cage closed under its sides' attach rule: the cage to save.
    pub cage: TSplineDef,
    /// The start's point for each of `cage`'s points.
    pub start: Vec<Vec3>,
    /// Whether each of `cage`'s points is free.
    pub free: Vec<bool>,
    /// One offset per free point, in point order: its absolute point less the start's.
    pub offsets: Vec<Vec3>,
    /// The lines the rule added first to close the cage to analysis-suitability.
    pub closed: Vec<TAddedLine>,
    /// The star points whose rings the closure split first.
    pub round_star: Vec<usize>,
}

/// Why a kernel does not answer a T-spline call.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TSplineError {
    /// A T-spline or an edit the kernel refuses, in the kernel's own words: a malformed mesh, a
    /// point or weight count that does not match it, squares that do not make a rectangle.
    #[error("{0}")]
    Invalid(Box<str>),
    /// The kernel has no T-splines (or the build has no kernel, `docs/design/kernel-layer.md` §3).
    #[error("T-splines are not supported: {0}")]
    Unsupported(Box<str>),
}

/// A kernel's T-splines ([`crate::OpKind::TSplines`]). Each call takes the T-spline whole and
/// checks it, as a saved one is untrusted.
pub trait TSplines: Backend {
    /// A flat cage over `size` (along x and y, its corner at the origin): `spans` squares each way,
    /// degree `degree` (odd) both ways, the cage's points even and the sheet exactly the rectangle.
    ///
    /// # Errors
    ///
    /// [`TSplineError`]: a size, span count or degree the kernel refuses.
    fn tspline_flat_cage(&self, size: [f64; 2], spans: [usize; 2], degree: usize) -> Result<TSplineDef, TSplineError>;
    /// A flat polygon of `n` sides inscribed in the `size[0] × size[1]` ellipse round the origin (a
    /// corner on +y), of `n` charts round one star point of valence `n` at the origin: each chart a
    /// kite of `spans × spans` squares, degree `degree` both ways, the sheet exactly the polygon.
    ///
    /// # Errors
    ///
    /// [`TSplineError`]: a side count, size, span count or degree the kernel refuses (a cubic needs
    /// 2 spans or more, a linear cage 1), or more than [`MAX_POINTS`] points.
    fn tspline_polygon_cage(&self, n: usize, size: [f64; 2], spans: usize, degree: usize) -> Result<TSplineDef, TSplineError>;
    /// The star points of `ts`: none on a cage of one chart.
    ///
    /// # Errors
    ///
    /// As [`TSplines::tspline_check`].
    fn tspline_stars(&self, ts: &TSplineDef) -> Result<Vec<TStar>, TSplineError>;
    /// The sides of the sheet `ts` makes: every chart side not joined to another, chart by chart in
    /// the order S0, S1, T0, T1, each with the side of the sheet it lies on ([`TSheetSide::run`]).
    /// A cage of one chart has its four.
    ///
    /// # Errors
    ///
    /// As [`TSplines::tspline_check`].
    fn tspline_sides(&self, ts: &TSplineDef) -> Result<Vec<TSheetSide>, TSplineError>;
    /// The name of the side of the sheet that chart `chart`'s side `side` lies on: the run of chart
    /// sides between two corners of the sheet, through the points where two charts meet on it,
    /// named by its lowest chart (the lowest side on a tie). Every chart side of a run gives the
    /// same name, which is how an attachment is saved. On a cage of one chart, `(0, side)`.
    ///
    /// # Errors
    ///
    /// As [`TSplines::tspline_check`]; a chart the cage does not have, a side joined to another
    /// chart (no side of the sheet), and a side of the sheet with no corner, a loop round a ring of
    /// charts (not yet built).
    fn tspline_sheet_run(&self, ts: &TSplineDef, chart: usize, side: TSide) -> Result<(usize, TSide), TSplineError>;
    /// The net of `ts` from one build: its lines, squares, frame points, star points and sheet
    /// sides, each as its own call gives it.
    ///
    /// # Errors
    ///
    /// As [`TSplines::tspline_check`].
    fn tspline_net(&self, ts: &TSplineDef) -> Result<TNet, TSplineError>;
    /// `ts` checked, as the kernel holds it: its points and weights as the kernel reads them back
    /// (a rational kernel keeps weighted points, so a point can come back a rounding apart), its runs
    /// the maximal ones.
    ///
    /// # Errors
    ///
    /// [`TSplineError::Invalid`]: a malformed mesh, or points or weights that do not match it.
    fn tspline_check(&self, ts: &TSplineDef) -> Result<TSplineDef, TSplineError>;
    /// Whether each control point is a frame point: hidden, it follows the cage's edge.
    ///
    /// # Errors
    ///
    /// As [`TSplines::tspline_check`].
    fn tspline_frame_vertices(&self, ts: &TSplineDef) -> Result<Vec<bool>, TSplineError>;
    /// The cage's lines, as pairs of control point indices.
    ///
    /// # Errors
    ///
    /// As [`TSplines::tspline_check`].
    fn tspline_cage_lines(&self, ts: &TSplineDef) -> Result<Vec<[usize; 2]>, TSplineError>;
    /// The cage's squares, with the surface's point at each one's middle.
    ///
    /// # Errors
    ///
    /// As [`TSplines::tspline_check`].
    fn tspline_cage_squares(&self, ts: &TSplineDef) -> Result<Vec<CageSquare>, TSplineError>;
    /// `delta`, one move per control point, with the frame points' moves set so the edge follows
    /// the cage's edge points.
    ///
    /// # Errors
    ///
    /// As [`TSplines::tspline_check`].
    fn tspline_edge_shares(&self, ts: &TSplineDef, delta: &mut [Vec3]) -> Result<(), TSplineError>;
    /// The weights of `ts` with the picked control points' (`picks`, none a frame point, none
    /// twice) changed by `change`, each keeping its place, and the hidden frame points' weights and
    /// places with their share, so the sheet's edge follows its edge points. The caller builds the
    /// cage from them, which refuses star faces whose weights are not provably positive.
    ///
    /// # Errors
    ///
    /// As [`TSplines::tspline_check`]; no pick, a pick that is no cage point or a frame point, a
    /// point picked twice, a factor that is not a positive number, a weight count other than the
    /// picks', and a new weight outside [`MIN_WEIGHT`] to [`MAX_WEIGHT`].
    fn tspline_weighted(&self, ts: &TSplineDef, picks: &[usize], change: TWeightChange<'_>) -> Result<TReweighted, TSplineError>;
    /// The factors the picked control points' weights may be scaled by ([`TWeightChange::By`]):
    /// exact to rounding, every factor inside building.
    ///
    /// # Errors
    ///
    /// As [`TSplines::tspline_weighted`]'s picks; a star net the construction refuses.
    fn tspline_weight_range(&self, ts: &TSplineDef, picks: &[usize]) -> Result<TWeightRange, TSplineError>;
    /// `ts` with the squares that hold the parameter points `squares` split in four: a cross in
    /// each, the new points on the cage. Each square is `(chart, [s, t])`, the point in that
    /// chart's parameters. A square in a star point's rings splits its cluster's rings instead, and
    /// the cage is closed to analysis-suitability after it ([`TSplit`]).
    ///
    /// # Errors
    ///
    /// As [`TSplines::tspline_check`]; a point in no square, a chart the cage does not have.
    fn tspline_split(&self, ts: &TSplineDef, squares: &[(usize, [f64; 2])]) -> Result<TSplit, TSplineError>;
    /// `ts` with the squares that hold the parameter points `squares` made one: two or more in one
    /// chart that make a rectangle. Each square is `(chart, [s, t])`, as [`TSplines::tspline_split`]
    /// takes them. A square in a star point's rings merges its cluster's last ring split back
    /// instead, when that is the inverse of one.
    ///
    /// # Errors
    ///
    /// As [`TSplines::tspline_check`]; squares that do not make a rectangle, or lie in two charts.
    fn tspline_merge(&self, ts: &TSplineDef, squares: &[(usize, [f64; 2])]) -> Result<TSplineDef, TSplineError>;
    /// `ts` with the squares that hold the parameter points `squares` cut in two through their
    /// middles, each by one line along or across the row they make (`cut`, [`TRowCut`]), the new
    /// points on the cage halfway along the squares' sides. Each square is `(chart, [s, t])`, as
    /// [`TSplines::tspline_split`] takes them. A square in a star point's rings splits its
    /// cluster's rings instead, once per cluster, and the cage is closed after it ([`TSplit`]).
    ///
    /// # Errors
    ///
    /// As [`TSplines::tspline_split`]; a block of squares that turns round a star point, naming
    /// a square, with the tip to pick those on one side of it.
    fn tspline_split_in_two(&self, ts: &TSplineDef, squares: &[(usize, [f64; 2])], cut: TRowCut) -> Result<TSplit, TSplineError>;
    /// [`TSplines::tspline_merge`], then the attachment rule for `sides` on its result, as
    /// [`TSplines::tspline_attach_rule`] takes them (with no side, the merge
    /// alone). A merge whose line
    /// the rule would put straight back (part of a line that runs on through an attached side's
    /// band) changes nothing, so it is refused with a tip instead.
    ///
    /// # Errors
    ///
    /// As [`TSplines::tspline_merge`] and [`TSplines::tspline_attach_rule`]; a merge the rule
    /// undoes, naming the line.
    fn tspline_merge_ruled(
        &self,
        ts: &TSplineDef,
        squares: &[(usize, [f64; 2])],
        sides: &[(usize, TSide, Continuity)],
    ) -> Result<TRuled, TSplineError>;
    /// `ts` refined, without changing its surface, so each side in `sides` can be attached at its
    /// order: the rows next to it a tensor, the locked rows of different sides apart. Each side is
    /// `(chart, side, order)`; on a cage of several charts it is the whole side of the sheet that
    /// chart side lies on ([`TSplines::tspline_sheet_run`]). A cage that is not analysis-suitable
    /// is closed to suitability first, which moves the sheet slightly where it adds lines, and may
    /// split the rings round a star point first ([`TRuled`]).
    ///
    /// # Errors
    ///
    /// As [`TSplines::tspline_check`]; an order the cage cannot take (G1 and up on a linear cage), a
    /// side [`TSplines::tspline_sheet_run`] refuses, and a cage of several charts that would need
    /// refining next to the side across its joins (not yet built).
    fn tspline_attach_rule(&self, ts: &TSplineDef, sides: &[(usize, TSide, Continuity)]) -> Result<TRuled, TSplineError>;
    /// Whether each control point of `ts` is locked by attaching `sides`, each `(chart, side,
    /// order)` as [`TSplines::tspline_attach_rule`] takes them.
    ///
    /// # Errors
    ///
    /// As [`TSplines::tspline_check`]; an order past G2.
    fn tspline_locked(&self, ts: &TSplineDef, sides: &[(usize, TSide, Continuity)]) -> Result<Vec<bool>, TSplineError>;
    /// `ts` as a surface body with its sides tied to edge chains or sketch curves: each tied side
    /// meets its chain exactly in position, and in tangent plane (G1) or normal curvature (G2) with
    /// the faces beside it, exactly where the neighbour allows and as measured otherwise
    /// ([`TSeam`]). `ts` is in the targets' and the curves' coordinates.
    ///
    /// # Errors
    ///
    /// The kernel's refusal, naming its cause: a closed chain, chains that do not meet at a corner
    /// of the sheet, a sheet that would wrap around the outside of a corner, an edge pick off the
    /// target, a side of the sheet tied twice (through two of its chart sides), and what
    /// [`TSplines::tspline_attach_rule`] refuses; for curves, G1 or G2, curves that leave a gap,
    /// branch or close on themselves (naming the curves by their labels), and a traced
    /// intersection curve.
    fn tspline_attached_sheet(&self, ts: &TSplineDef, ties: &[TTie<'_, Self::Form>]) -> Result<TAttached<Self::Form>, Self::Error>;
    /// `ts` as a surface body: an open shell of faces whose normals follow `∂S/∂s × ∂S/∂t`. With
    /// `one_face`, the grid lines are first carried across so the sheet is one tensor face.
    ///
    /// # Errors
    ///
    /// The kernel's refusal of the T-spline or of the sheet it makes.
    fn tspline_sheet(&self, ts: &TSplineDef, one_face: bool) -> Result<Self::Form, Self::Error>;
    /// [`TSplines::tspline_sheet`], with the notes its result carries from the same build: one per
    /// star point whose ring is degenerate, so its tangent plane is not certified ([`TStar::note`]).
    ///
    /// # Errors
    ///
    /// As [`TSplines::tspline_sheet`].
    fn tspline_sheet_noted(&self, ts: &TSplineDef, one_face: bool) -> Result<(Self::Form, Vec<String>), Self::Error>;
    /// The opening `fill` names filled with a T-spline sheet: its rim read as
    /// one loop, laid out as a cage, started smooth inside, met at each edge at its order, and,
    /// with [`TFill::join`], sewn into the target. A saved fill ([`TFill::saved`]) is built again
    /// from the start the rim gives now plus its offsets, so the inside follows the rim.
    ///
    /// # Errors
    ///
    /// The kernel's refusal, in its words, naming its cause and a way out: edges that do not close
    /// one loop, several openings, a cusp, a slit or a fold, a rim with one corner, a layout or
    /// sizes it cannot take, a corner the fill cannot leave smoothly, and with Join, a rim edge the
    /// fill could not be sewn along. For a saved fill also: a cage not of the rim's layout (its
    /// corners changed upstream), an offset count other than the free points'.
    fn tspline_fill(&self, fill: &TFill<'_, Self::Form>) -> Result<TFilled<Self::Form>, Self::Error>;
    /// `cage`, the cage of the fill `fill` names (its `saved` not read) after an edit of its grid (a
    /// split, a split in two, a merge, a weight change) or a change of the orders `fill` names, rebased:
    /// closed under its sides' attach rule at their orders, the start solved on it, and each free
    /// point's offset its absolute point less the start's, so the shape does not move at the edit.
    ///
    /// # Errors
    ///
    /// As [`TSplines::tspline_fill`]'s rim; a cage not of the rim's layout (another degree, other
    /// charts, a side of the layout it has not), in the kernel's words.
    fn tspline_fill_rebase(&self, fill: &TFill<'_, Self::Form>, cage: &TSplineDef) -> Result<TFillRebased, Self::Error>;
    /// The face `replace` names replaced by a T-spline sheet: laid out on its
    /// loops, started, fitted to the face, met at its edges at their orders and sewn back into the
    /// body in its place, with the fit's report. A saved replacement ([`TReplace::saved`]) is built
    /// again from the start and fit on its grid plus its offsets, with no fit of its own.
    ///
    /// # Errors
    ///
    /// The kernel's refusal, in its words, naming its cause and a way out: a face round its
    /// surface's seam, a pole or a cone's tip, an open or shared edge, loops that touch, what Fill
    /// refuses, a sewing that does not glue or close; for a saved one a cage not of the face's
    /// layout and an offset count other than the free points'.
    fn tspline_replace(&self, replace: &TReplace<'_, Self::Form>) -> Result<TReplaced<Self::Form>, Self::Error>;
    /// [`TSplines::tspline_fill_rebase`] for a replacement: `cage` closed under its sides' rule, the
    /// start and fit solved on it, each free point's offset its absolute point less the start's.
    ///
    /// # Errors
    ///
    /// As [`TSplines::tspline_replace`].
    fn tspline_replace_rebase(&self, replace: &TReplace<'_, Self::Form>, cage: &TSplineDef) -> Result<TFillRebased, Self::Error>;
}
