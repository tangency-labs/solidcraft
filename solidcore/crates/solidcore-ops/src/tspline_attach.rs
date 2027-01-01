//! A T-spline sheet with sides attached to edge chains of other bodies: each side meets its chain
//! exactly in position, and in tangent plane (G1) or normal curvature (G2) with the faces beside
//! it, exactly where the neighbour allows it and as measured at stations otherwise.
//!
//! Sequencing only, as [`crate::surface_cvs`] sequences `srf_match`: the chain read from the
//! target's record, each edge's case decided from the record (the neighbour's iso line, a plane,
//! a cylinder or cone, a sphere, a surface of revolution, or sampled), the cage fitted
//! (`solidcore_nurbs::tspline::attach`), the boundary data and exact strips built
//! (`solidcore::nurbs::srf_attach`), and the seams measured with the kernel's continuity query.
//!
//! **The sequence** ([`attached_sheet`]):
//! 1. The cage refined so each attached side keeps the attachment rule (`attach_rule`).
//! 2. Each chain read from its target: closed chains refused, each edge's curve as an exact
//!    homogeneous spline on its interval (a circle or ellipse with no NURBS form converted
//!    exactly, `chain::conic_nurbs`). The side's ends are paired with the chain's ends
//!    (`chain::runs_with_chain`) and the chain's vertices placed on the side by arc length
//!    (`chain::split_points`), each on the grid's line it lies beside (Places that are one, below);
//!    the smooth ones move once the exact fields are read (step 3).
//!    Where two attached sides share a sheet corner, their chains must meet there.
//! 3. Per edge (G1 and up): the neighbour, one of the edge's uses (a pin's face, else the face
//!    whose continuation is nearest the free row's direction at the edge's middle: a periodic
//!    face's seam edge chooses between its two uses), then its case from the record (an iso
//!    line of the face's NURBS form; else by the surface kind with the kernel's exact on-surface
//!    and crossing predicates; else sampled) and its field, `+u` into the face from the loop's
//!    orientation. The exact fields come first: their curves say how fast the chain runs, and so
//!    where its smooth vertices meet the side (Smooth vertices, below). The others are then sampled
//!    between the places so found.
//! 4. Per side, its plan (`side_plan`) over the side's pieces, one per stretch between chain
//!    vertices and the corner faces' ends, with the free row's vector and one cage span of fade
//!    at each piece end, and the pull between them following the free row all along the side
//!    (`SidePlan::follow`), read at the lines of the grid; its ends where the adjacent side is attached too are corners. A
//!    kernel failure along a side that names no cause of its own is told in words naming the
//!    side, with a tip, not as a bare status. Then each
//!    corner of two attached sides solved from both plans (`corner_solve`, the T side as `a`):
//!    one corner point, the conditions the two neighbours share, C2 fades of what no surface
//!    holds. Then each side's rows (`side_rows`), and the pieces' `T_0` end points made one
//!    point, their mean, at each piece end (`meet_at_vertices`).
//! 5. The cage's locked rows fitted to the targets at the sides' stations, each read at the place of
//!    its edge the kernel gives it (`spacing::cage_places`), where the cage can follow the edge
//!    without a row turning back on itself however unevenly the edge runs (`fit_sides`; on a
//!    sheet of one chart, on equal orders the T side wins a point both fit, the attachment's one
//!    tie rule; on an atlas the runs are fitted in a fixed order, which cannot make the T side
//!    win at every corner of, say, an n-gon, so there the cage's winner at a corner and
//!    `corner_block`'s may differ: the faces are exact either way, only the cage's closeness to
//!    them differs). A fill's and a replacement's cage is fitted at the stations themselves (Smooth
//!    vertices, below), and to rows without the changes of slope at the joints
//!    (`side_rows_unturned`); its strips take those.
//! 6. The sheet's faces: the fitted cage cut into its rectangles (`attached_pieces`), each
//!    side's strips and corner faces made exact together (`exact_side`), each corner face from
//!    its two sides' versions (`corner_block`: both edges, the winner's overlap), the core
//!    unchanged; then their sides keyed sheet-wide, as every T-spline sheet's faces are
//!    (`solidcore_nurbs::tspline::sheet::keyed`).
//! 7. Each side's seam measured at stations against the neighbour faces with the kernel's
//!    continuity query (a corner face at twelfths of it, so at its thirds and middle), and the
//!    flip widgets of the edges with two faces. A seam is reported exact when every edge's field
//!    is the neighbour's own, no residual above rounding was faded at a vertex inside the side
//!    (`SideTargets::faded`), and each of its corners holds fully (`CornerHold::full`).
//!
//! Every kernel call takes the current cancel token ([`crate::cancel`]).
//!
//! **Sheets of several charts** ([`attached_sheet_on`]). A tie
//! names a side by its chart; the side is a run of chart sides through joins
//! (`solidcore_nurbs::tspline::attach::SheetRun`), and every step above reads the run, in its
//! parameter, through the cage's `…_on` calls. The run's joins are breaks of the side like its
//! corner faces' ends, since a strip lies in one chart. Its strips, cut chart by chart, are made
//! exact together: each is turned into the run's frame (the strip frame of its chart's side, its
//! `u` negated where the run goes against the chart, its `v` knots, one span across, relabelled to
//! the first face's: an affine change of parameter, so the same surface), and turned back after.
//! At each join the first strip's end column is copied to the next strip's start column
//! (`share_column`): the two are the same in exact arithmetic (one target value at the join, and
//! the rows above the locked ones cut from two charts' copies of one sheet), and the copy makes
//! the column one, bit for bit, as a join asks. Their difference before is measured
//! and reported ([`SideSeam::join_mismatch`]). It has no counted floor yet: the copies' one-tensor
//! forms the rows come from carry no counted rounding (the `atlas` and `sheet` module notes of
//! `solidcore_nurbs::tspline`), as every edge of an attached sheet takes the body's tolerance, so
//! the seam reports it and does not judge it. The chain's vertices are mapped once to their charts'
//! values, and the side's breaks are taken back from those values, so every target piece is one
//! face (a vertex within the map's rounding of a join is the join). Corner faces lie in one chart
//! and are made as before. The faces are keyed with the sheet's star faces
//! (`TSpline::keyed_chart_faces`). A sheet of one chart goes through the same steps, every map the
//! identity, so it keeps its faces bit for bit.
//!
//! **Places that are one.** What meets a side (the chain's vertices, the joints of a neighbour's
//! field such as the arcs of a circle, the grid's lines, the faces' ends) is placed on it once, by
//! the rule of the kernel's `chain` module notes, before anything is cut; every later step reads
//! that place:
//! - an edge's ends are put on its curve's knots, and on its neighbour's, where they are one point
//!   within the edge's tolerance (or its body's, the larger; a curve chain's tie tolerance), as its
//!   curve and field are read (`chain::settled_range`);
//! - a chain vertex meets the side on the grid's line it lies beside (`chain::settled`), so no face
//!   is cut a sliver wide. The grid is the one the faces are cut from, a thin band's lines among its
//!   own. A smooth vertex goes on a line by a smaller measure (Smooth vertices, below);
//! - a joint inside an edge, of its field or of its curve's speed, meets the side where the edge's
//!   speed along it is continuous (`chain::joint_places`), and on a line only where the two are one
//!   point to the kernel's checks: anywhere else the sheet creases behind the joint. It cuts no face,
//!   and the span it leaves beside a line may be thin. An edge meets the side by the map through its
//!   two vertices and its joints, affine between them ([`EdgeWork::joints`], [`field_param`]);
//! - a face's end inside an edge (a line of the grid) is read on the edge's curve by that map, and
//!   there it is the curve's knot where the two are one point (`chain::onto_knot`). The two pieces
//!   at a face's end read it alike.
//!
//! **Smooth vertices** ([`place_vertices`]). Where two edges of a chain meet with one tangent, at one
//! order, a jump of the chain's speed makes the normals of the two strips differ along the line where
//! they meet, everywhere but at the edge and far from it. So such a vertex meets the side where the
//! speed is continuous (`chain::vertex_places`), as a joint inside an edge does, and the cage reads the
//! edges on both sides of it as one ([`places_of`]). It goes on a line of the grid only where the two
//! are one point to the kernel's checks, or, on a line where a face ends anyway ([`face_ends`]), where
//! the face between would be too thin to thicken. A vertex a stop pins and a kink of the loop stay
//! where they are, so a jump of the speed at a smooth one of those leaves a crease.
//! The vertices of a closed chain, of a fill and of a replacement stay by arc length too, and leave
//! theirs. A fill's sheet is laid out by arc length before it is attached, and round a smooth rim the
//! speeds' ratios multiply from edge to edge: with the vertices moved, 42 of 75 fills of rims with
//! very uneven handles were refused or not valid that are valid without. Nor are a fill's and a
//! replacement's rows shortened where the rim turns towards the sheet (`SidePlan::keep_lengths`).
//!
//! Ops computes no geometric quantity (docs/layers.md §4): every point, direction, length and
//! derivative comes from a kernel call. The parameter bookkeeping that is left (affine maps of
//! intervals, the middle of an interval, negated knots, the length of a knot span, the knots of a
//! sampled field) is in `params`; its stations are the kernel's sites on those knots
//! (`field::sample_sites`).
//!
//! **Closed chains and filled sheets** ([`attached_sheet_with`]). A tie whose run is closed
//! (`SheetRun::closed`, a sheet side with no corner round a ring of
//! charts) or meets itself at one corner (`SheetRun::meets_itself`, the corner ring's run from its
//! corner round to it) takes a closed chain, and only such a tie does: an open run still refuses a
//! closed chain (today's message), and a closed or self-meeting run refuses an open one, naming the
//! side. A closed chain is turned to start at the target vertex the run's anchor is pinned to: the
//! vertex a stop at the anchor names (`TieLayout::stops`); a chain of one edge has only that vertex;
//! a chain of several edges with no anchor stop is refused, naming the side, since starting it
//! anywhere else would twist the strips round the loop. It is read in two steps, with no geometry
//! computed here:
//! - **pairing:** which way the side runs round the chain, by the kernel's `chain::runs_with_cycle`
//!   (the chain's points at eighths of each edge against the side's points where the split puts
//!   them, each way round), checked against the loops' turning (`chain::cycles_turn_alike`, by
//!   their vector areas); where the two disagree (a side far from its loop or turned
//!   against it) the side is refused by name; `chain::runs_with_chain`, which pairs two ends, is not
//!   used;
//! - **split points:** `chain::split_points` (or `split_points_pinned` with stops) on the chain from
//!   the anchor with `range = [u_anchor, u_anchor + period]`, its last value the anchor one period
//!   on, arc length proportional between stops.
//!
//! A closed run's targets are planned by the kernel's `loops::closed_side_plan`, its anchor one
//! inner vertex with the constant `K` between its last piece's scale and its first's; the curve is
//! made one point there by `loops::meet_at_wrap`. Its faces follow as for an open run, except that
//! the wrap pair at the anchor (the last face, the first) shares its column by
//! `share_column_scaled(last, first, K)`, its measured mismatch, after the scaling, joining
//! [`SideSeam::join_mismatch`]. A self-meeting run's corner would be solved with its one plan read
//! at its two ends (`corner_solve` unchanged), its corner face's two versions made one by
//! `corner_block` as any corner's: that wiring is in place, but such a side is refused by name until
//! its layout (Fill's corner ring) builds and tests it. Per tie, a [`TieLayout`] may pin the run's
//! join points or chart lines to chain vertices (stops) and name the chain's vertices
//! that are kinks of the loop, with the loop's G0 bisector there, which the G1/G2 cross direction
//! follows.
//!
//! **Sides tied to sketch curves** ([`attached_sheet_tied`], [`CurveTie`]). A side may follow a
//! chain of sketch curves, planar or 3D, in place of a
//! body's edges, at Touch (G0) only: a curve has no faces beside it, so a tie above G0 is refused
//! before anything is built. Each picked curve's record pieces are read as exact splines on their
//! intervals (as an edge's curve is, `record_curve`) and joined into one spline
//! (`chain::join_pieces`), so one picked curve gives one strip; the curves are put end to end by
//! `chain::curve_order` within the tie's tolerance (a branch, a gap or a closed chain refused,
//! naming the curves; [`curve_chain`] gives the same answer to a caller that names them its own
//! way), and the side's ends paired with the chain's ends as an edge chain's. The chain's ends are
//! points with the tie's tolerance, so a corner with an edge side meets within the larger of that
//! and the edge's vertex tolerance. The field is the curve alone (`FieldKind::None`), as at G0 on
//! an edge, and the seam's gap is measured from the curve to the sheet's strips at the same stations
//! (the kernel's `gap_over_surface`). A closed run (a ring's side) is not tied to curves yet.
//!
//! **Per-edge orders** ([`attached_sheet_ordered`], [`EdgeOrders`]). A tie may give its links their
//! own orders, so a side is tangent
//! along some edges and only touching along others. The side's highest order sets its band
//! (`attach_rule_report`); each edge's neighbour and field are read at its own order, each piece is
//! planned at its edge's (`side_plan_orders`, `closed_side_plan_orders`: where the order drops at a
//! vertex the rows up to the lower order share one value there, the higher piece's rows above it
//! its own, the free row the higher piece's), each corner is solved and its face made at the order
//! of the side's piece at the corner (`corner_solve`, `corner_block`: with one order, the side's,
//! so a side of one order is refused as it always is), the cage's columns are fitted and locked to
//! their own depths
//! (`fit_sides_pieces_on`, `locked_pieces_on`; a station's jet is the higher piece's at a change),
//! and the faces are made with `exact_side_orders`: one degree across, the higher face's orders
//! above the lower's eased to the lower face's built cross derivatives extended to second order
//! along the side, so the two faces meet C2 across the vertex's column (no crease), its
//! column there the lower's, bit for bit, the difference before joining
//! `SideSeam::join_mismatch`. Each ease ends on a cage line (`ease_end`): the one nearest one cage
//! span from the vertex on the higher face's side, through faces of its order, or the last such
//! face's far end, so it adds no knot value. A seam is measured on each edge at its own order, the
//! stations inside the eases apart (`SideSeam::ease_angle`, `SideSeam::ease_curvature`); the eases
//! are not counted against `SideSeam::exact`, as corners fading to G0 are not. A closed run's
//! anchor station is held by its first piece and, one period on, by its last. Where a
//! chain vertex inside a corner face raises the order away from the corner, the piece beyond it
//! holds the corner's order only inside the corner face (`corner_block` keeps its side's jet to the
//! corner's order), and its own from the corner face's far edge on. A tie whose
//! links share one order takes the paths above with one order, call for call, so its result is
//! today's bit for bit.
//!
//! **Plain or leaning** ([`attached`]). A sheet is built plain first: every row square to the edge beside a free
//! end, and the joints and smooth vertices on the side by length. That is what sheets were before their rows
//! could lean, so a sound sheet keeps its shape, bit for bit. Where the plain sheet cannot be built, or has a
//! fault that shows (the kernel's `Faults`), it is built with leaning rows and with its joints where the speed is
//! continuous, as described above, and where that has a fault too, so and with square rows. Such a sheet is
//! taken where it is clearly better. The faults:
//! - it is folded: the kernel's check of a body refuses one of its faces, or it turns over (as a fill's is read, below);
//! - it is flat and misses its outline by more than a thousandth, a dent or a bulge at a free end. The
//!   outline is known: the edges and the cage's own sides, as at Touch;
//! - it leaves its plane and has a crease of more than 0.3 degrees inside a chart: beside a joint where the
//!   speed jumps. Between flat faces such a jump leaves none.
//!
//! Neither sheet is the better one everywhere: leaning rows follow a sheet at a slant, but where an edge ends
//! steeply on a coarse grid they may swing the strip out past the sheet's own side, or fold it.
//!
//! **Thin bands** ([`attached_sheet_banded`], [`Band`]). A Tangent or Curvature side may keep its
//! change of tangent and curvature within a
//! thin band, a fraction of the first cell from the side (`solidcore_nurbs::tspline::attach`, Thin
//! bands) where it is asked for; every other side is [`Band::Spread`], the cage's own reach, and a
//! side at Touch has none. The band's lines are derived at each build and never saved, and no star
//! point's rings are ever split for them. A band whose lines would need that does not fit the
//! grid: its side is built Spread and reports no band ([`SideSeam::band`]), so an edit that takes a
//! band's room away still gives a sheet. Steps 1 to 4 run on the saved cage as before, so every
//! target is the one the side has without the band: its free row (a thin side's first inner row at
//! G1 and G2 alike: at G2 it is the tangent's handle, not a locked row), its fades, its eases and
//! its corner faces are the saved cage's. Step 5 fits the saved cage with each thin side at G0 (the sheet
//! follows a moving edge), which is the cage [`AttachedSheet::cage`] gives back to be saved; then
//! the band's lines are added (`banded_on`, the surface unchanged) and every side fitted at its
//! orders on that cage ([`AttachedSheet::banded`]), each side's targets regrouped onto the banded
//! cage's faces first (`targets::regrouped`): cut where a band's corner face ends, joined where the
//! saved cage's corner face ended, so a corner face is exactly its face and the corner's fades and
//! slopes keep the saved corner face's length, running through the band's columns (the kernel's
//! `targets` notes, Faces of a thin band). Steps 6 and 7 run on the banded cage, an ease at an order
//! change over the saved cage's lines. The saved cage locks a thin side's frame and edge rows only.
//! Each thin side's seam reports its band ([`BandSeam`]): its fraction, its width from the side to
//! its inner edge at the run's stations, that edge as a polyline to draw, and the least principal
//! radius over the faces inside it from their exact derivatives at stations (the kernel's
//! `strip::least_radius`). Nothing refuses a tight band (no floor: how tight is too tight depends
//! on the wall asked for later); the
//! radius tells how far the sheet may be thickened there. A sheet whose sides are all Spread is
//! built call for call as before. Fill and Replace attach every side Spread, at every order.
//!
//! **What a fill tells** ([`attached_sheet_following`] told as a fill). Two things a seam's gap and angle
//! do not show, read off the finished sheet; neither refuses it or changes it.
//! - *A tight corner* ([`SideSeam::tight_corners`]): an edge that turns like a corner (the kernel's
//!   `rounded_corner`), lies between two neighbouring lines of the grid with none inside it, and
//!   beside which, over that cell, the sheet bends tighter than the corner itself. The grid cannot
//!   follow such a corner. Rounded rectangles in a tube of radius 25 bent to 0.02 with corners of 3
//!   at Tangent, and no tighter than about the corner once a line fell inside it. Both tests compare
//!   lengths of the same part, so a scaled copy reads the same: a chain's vertex beside a line is on
//!   it here ([`SideWork::splits`]). It also tells mild cases, so the note gives both radii. How the
//!   rim is cut into edges matters: a corner in two edges that each turn by less than a corner is
//!   not told.
//! - *A sheet that turns over* ([`AttachedSheet::turned_over`]): somewhere in it two neighbouring
//!   stations' normals point against each other (the kernel's `turned_over`): it turns by more than a
//!   right angle within a 16th of a square of the grid. A sign, with no size in it.
//!
//! Not upstream. Deviations: none (no upstream counterpart). A rational pcurve is not read as
//! an iso line (its edge is then classified by its surface kind). A converted conic's spline
//! parameter is its angle only at its knots, so a sampled field reads the pcurve at the angle
//! `chain::conic_angle` gives; the seam is measured over the same fractions of the edge's
//! interval. An edge on a traced intersection curve is refused: it has no exact spline form.

use solidcore::geom::extent1d::Extent1d;
use solidcore::geom::tol::ANG_TOL_DEG;
use solidcore::kernel::CancelToken;
use solidcore::nurbs::b_spline_curve::BSplineCurve;
use solidcore::nurbs::b_spline_surface::BSplineSurface;
use solidcore::nurbs::crv_basic::Curve as NurbsCurve;
use solidcore::nurbs::funcs_basic::CurveFunction;
use solidcore::nurbs::geom::Rectangle;
use solidcore::nurbs::knots::Side as Span;
use solidcore::nurbs::math::{CPoint, NOW};
use solidcore::nurbs::srf_attach::chain;
use solidcore::nurbs::srf_attach::corner::{corner_solve, CornerEnd, CornerHold, CornerSide};
use solidcore::nurbs::srf_attach::field::{self, Ruling, Sense};
use solidcore::nurbs::srf_attach::loops::{
    closed_side_plan, closed_side_plan_orders, meet_at_wrap,
};
use solidcore::nurbs::srf_attach::spacing::cage_places;
use solidcore::nurbs::srf_attach::strip::{
    corner_block, exact_side, exact_side_orders, nurbs_from_surface, share_column,
    share_column_scaled, surface_from_nurbs, surface_from_tensor, version_scale, OrderDrop,
    KNOT_REACH, WEIGHT_BOUND,
};
use solidcore::nurbs::srf_attach::targets::{
    curve_knots, jet_across, joints, meet_at_vertices, regrouped, side_plan, side_plan_orders,
    side_rows, side_rows_unturned, Piece as TargetPiece, SideInput, SidePlan, SideTargets, Vertex,
    ROW_ALONG, WRAP_END, WRAP_START,
};
use solidcore::nurbs::srf_attach::{CrossField, FieldKind, PieceTargets};
use solidcore::nurbs::srf_basic::{Direction, Surface as Net};
use solidcore::nurbs::srf_tool::p1::extract_patch;
use solidcore::nurbs::srf_tool::p3::join;
use solidcore::query::continuity::{continuity_over_surfaces, gap_over_surface};
use solidcore::query::edge_turn::{angle_between_deg, directions_aligned};
use solidcore::query::rim_turn::rounded_corner;
use solidcore::query::sheet_bend::{
    crease_between, crease_inside, flat, least_radius, refused_by_the_check, turned_over, Faults,
    FlatOutline,
};
use solidcore::SolidError;
use solidcore::Vec3;
use solidcore_nurbs::tspline::attach::{
    ChartPieces, Piece as CagePiece, PieceOrder, RunBand, RunFit, RunFitPieces, RunLine, RunPart,
    RunPieces, SheetRun, Side, Stop,
};
pub use solidcore_nurbs::tspline::attach::{BAND_LEAST, BAND_MOST};
use solidcore_nurbs::tspline::sheet::{SideCut, Unkeyed};
use solidcore_nurbs::tspline::{SplineError, TSpline};
use solidcore_record::brep::{
    Brep, Curve, Curve2, Edge, Face, Frame as RecordFrame, Loop, OrientedEdge, Surface,
};

use crate::body::Body;
use crate::error::status;
use crate::eval_curve::ExactCurve;
use crate::eval_surface::{ExactSurface, Form};
use crate::session::with_body;
use crate::{Error, Result};

/// One side tied to a chain of edges of a target body.
#[derive(Clone, Debug)]
pub struct Tie<'a> {
    /// The side tied.
    pub side: Side,
    /// The order: 0 (G0), 1 (G1) or 2 (G2).
    pub order: usize,
    /// The target body's record.
    pub target: &'a Brep,
    /// The chain: indices into `target.edges`, in order along the chain, each with whether the
    /// chain runs along the edge's own direction. A closed chain (of a closed or self-meeting run,
    /// module notes) starts at the vertex the run's anchor or corner is pinned to.
    pub chain: Vec<(usize, bool)>,
    /// Pinned neighbour faces: an edge of the chain (index into `target.edges`) and the face
    /// (index into `target.faces`) it continues. Edges not listed choose automatically.
    pub pins: Vec<(usize, usize)>,
}

/// One side tied to a chain of sketch curves, planar or 3D, in place of a body's edges (module
/// notes): at Touch (G0) only.
#[derive(Clone, Debug)]
pub struct CurveTie {
    /// The side tied.
    pub side: Side,
    /// The order: 0 (G0). An order above it is refused: a curve has no faces beside it.
    pub order: usize,
    /// The picked curves, in any order and either way round: each picked curve's pieces in order
    /// along it, each a record curve on its interval, running on from where the one before ends.
    pub curves: Vec<Vec<(Curve, [f64; 2])>>,
    /// Where two picked curves meet, and two pieces of one curve: their ends within this. Also
    /// the chain ends' tolerance where a corner is shared with another attached side.
    pub tolerance: f64,
}

/// A tie by the source of its chain: a body's edges or sketch curves.
#[derive(Clone, Debug)]
pub enum Tied<'a> {
    /// A chain of a body's edges.
    Edges(Tie<'a>),
    /// A chain of sketch curves.
    Curves(CurveTie),
}

impl Tied<'_> {
    /// The side tied.
    #[must_use]
    pub fn side(&self) -> Side {
        match self {
            Tied::Edges(t) => t.side,
            Tied::Curves(c) => c.side,
        }
    }

    /// The order: 0 (G0), 1 (G1) or 2 (G2).
    #[must_use]
    pub fn order(&self) -> usize {
        match self {
            Tied::Edges(t) => t.order,
            Tied::Curves(c) => c.order,
        }
    }

    /// The tie at G0, its edges unpinned.
    fn touching(&self) -> Self {
        match self {
            Tied::Edges(t) => Tied::Edges(Tie {
                order: 0,
                pins: Vec::new(),
                ..t.clone()
            }),
            Tied::Curves(c) => Tied::Curves(CurveTie {
                order: 0,
                ..c.clone()
            }),
        }
    }
}

impl<'a> From<Tie<'a>> for Tied<'a> {
    fn from(t: Tie<'a>) -> Self {
        Tied::Edges(t)
    }
}

impl From<CurveTie> for Tied<'_> {
    fn from(c: CurveTie) -> Self {
        Tied::Curves(c)
    }
}

/// Why picked curves make no open chain: re-exported from the kernel's `srf_attach::chain`.
pub use solidcore::nurbs::srf_attach::chain::ChainBreak;

/// One face of the attached sheet: a rectangle of the T-spline's (s, t) domain (`rect`) and its
/// exact surface on it, `s` along the surface's u and `t` along its v, its sides keyed sheet-wide
/// as every T-spline sheet's are ([`solidcore_nurbs::tspline::sheet`]).
pub use solidcore_nurbs::tspline::sheet::SheetFace;

/// What a filled sheet's tie adds (module notes). Its
/// vertices are the chain's, as the tie gives it: vertex `i < n` the start of its edge `i`, vertex
/// `n` the end of its last (`n` its edge count; on a closed chain the anchor again).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TieLayout {
    /// Stops: a vertex of the chain and the cage place it is pinned to (a join point or a chart
    /// line of the run), in order along the chain.
    pub stops: Vec<(usize, Stop)>,
    /// The vertices of the chain that are kinks of the loop (split points, passed reflex
    /// vertices), each with the loop's G0 bisector there (the kernel's `loops::kink_bisector`):
    /// each piece's G1/G2 cross direction there is that bisector projected into its tangent plane.
    pub bisect: Vec<(usize, [f64; 3])>,
}

/// How far an attached side's change of tangent and curvature reaches into the sheet (module
/// notes, Thin bands): one per tie for [`attached_sheet_banded`]. A side at Touch (G0) has no band
/// whichever is given.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Band {
    /// The cage's own reach: about two cells in from the side at G1, three at G2.
    Spread,
    /// A thin band of this fraction of the first cell, from [`BAND_LEAST`] to [`BAND_MOST`]:
    /// outside it the sheet is the saved cage's shape. Built Spread where it does not fit the grid
    /// (`TSpline::banded_on`).
    Thin(f64),
}

/// A side's thin band as built ([`SideSeam::band`]; module notes, Thin bands): what the reply and
/// the cage editor show of it. Measured, never judged: no floor refuses a tight band.
#[derive(Clone, Debug, PartialEq)]
pub struct BandSeam {
    /// The band's fraction of the first cell.
    pub fraction: f64,
    /// The least and the most width of the band, from the side to its inner edge, at the run's
    /// stations (the cage's span lengths vary along the side).
    pub width: [f64; 2],
    /// The least principal radius over the band's faces, from their exact derivatives at stations
    /// (the strip's and the part of the faces behind it inside the band); `None` where the band is
    /// flat at every station.
    pub radius: Option<f64>,
    /// The band's inner edge on the sheet at the run's stations, in the run's order: the strip to
    /// draw lies between it and the side.
    pub inner: Vec<[f64; 3]>,
}

/// How one attached side meets its chain.
#[derive(Clone, Debug, PartialEq)]
pub struct SideSeam {
    /// The chart of the side's name: the lowest chart of its run (0 on a sheet of one chart).
    pub chart: usize,
    /// The side, of that chart.
    pub side: Side,
    /// Whether the order holds exactly along the whole side: every edge of the chain has the
    /// neighbour's own field, and no residual above rounding was faded at a vertex inside the
    /// side (where two neighbours disagree, the order holds only outside the fade). The corners
    /// where the orders above G0 fade to G0, are not counted.
    pub exact: bool,
    /// The largest gap measured at stations.
    pub gap: f64,
    /// The largest normal angle measured at stations, radians, outside the eases where the order
    /// changes along the side (those are `ease_angle`).
    pub angle: f64,
    /// The largest normal-curvature jump measured at stations.
    pub curvature: f64,
    /// At the side's start and end, where the adjacent side is attached too: what holds at the
    /// corner (`exact` counts these).
    pub corners: [Option<CornerHold>; 2],
    /// At the joins of the side's run, the largest difference of the two charts' strip columns
    /// before they were made one, in the 1-norm of the four homogeneous coordinates (the kernel's
    /// `share_column`, as `corner_block` measures its overlap): rounding where the run is right
    /// (module notes). 0 on a side with no join. A closed run's wrap pair is measured after its
    /// scaling by `K` (`share_column_scaled`). Where the order changes along the side, the higher
    /// face's column at the vertex before it was made the lower face's is measured too
    /// (`SideFaces::drop_mismatch`; module notes, Per-edge orders).
    pub join_mismatch: f64,
    /// Where the order changes along the side, the largest normal angle measured inside the
    /// eases (radians): the higher order holds from each ease's far end on, and `angle` leaves
    /// these stations out. 0 on a side of one order.
    pub ease_angle: f64,
    /// The largest normal-curvature jump measured inside the eases, as `ease_angle`.
    pub ease_curvature: f64,
    /// At how many lines of the grid the sheet's own points beside the side lie back over the faces
    /// it is attached to, and how many were read (the kernel's `SidePlan::turned_back`): there the
    /// sheet leaves the faces as its order asks and must turn back sharply, so it folds or nearly
    /// does. `[0, _]` where it leaves them everywhere; `[0, 0]` at G0, and for Fill and Replace: their
    /// rows are their own start's, which crosses an opening square to its faces or a little past it.
    pub turned_back: [usize; 2],
    /// The rounded corners of the edges beside which the sheet bends tighter than the corner itself
    /// (module notes, What a fill tells); `None` where there is none, and for an attachment and a
    /// replacement, which are not asked.
    pub tight_corners: Option<TightCorners>,
    /// The side's thin band as built; `None` for a Spread side, a side at G0 and one whose thin
    /// band does not fit the grid.
    pub band: Option<BandSeam>,
}

/// The rounded corners a side's sheet bends tighter than ([`SideSeam::tight_corners`]): how many, and
/// the one it bends tightest beside.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TightCorners {
    /// How many of the side's edges are such corners.
    pub count: usize,
    /// The middle of the corner's edge.
    pub at: [f64; 3],
    /// The corner's own radius (the kernel's `rounded_corner`).
    pub radius: f64,
    /// The sheet's least principal radius beside the corner, over the grid cell it lies in, measured at
    /// stations.
    pub bend: f64,
}

/// The neighbour face an attached edge with two faces continues, for the flip widget.
#[derive(Clone, Debug, PartialEq)]
pub struct Flip {
    /// The chart of the name of the side whose chain holds the edge ([`SideSeam::chart`]).
    pub chart: usize,
    /// The side whose chain holds the edge, of that chart.
    pub side: Side,
    /// The edge (index into the target's edges).
    pub edge: usize,
    /// The face continued and the other face (indices into the target's faces).
    pub faces: [usize; 2],
    /// The edge's middle point.
    pub at: [f64; 3],
    /// The unit direction from `at` into the face continued, across the edge.
    pub into: [f64; 3],
    /// A point on the face continued and one on the other face.
    pub points: [[f64; 3]; 2],
    /// Whether a pin chose the face.
    pub pinned: bool,
}

/// An attached sheet: its faces, its fitted cage, the locked points and what was measured.
#[derive(Clone, Debug)]
pub struct AttachedSheet {
    /// The cage to save and edit: after the attachment rule and the fit of its locked rows, a side
    /// with a thin band fitted at G0 only (module notes, Thin bands). With no thin band, the cage
    /// the sheet is built from.
    pub cage: TSpline,
    /// Whether each of `cage`'s points is locked: the frame and edge rows of every attached side,
    /// and the first inner row of a Spread side at G2 (that row is a thin side's tangent handle).
    pub locked: Vec<bool>,
    /// The cage the sheet is built from: `cage` with the thin bands' lines and its locked rows
    /// fitted at every order (what Detach keeps). `cage` itself where no side has a thin band.
    pub banded: TSpline,
    /// The sheet's faces: core, strips (one per chain edge) and corners, rectangles of one domain.
    pub faces: Vec<SheetFace>,
    /// One per tie, in the ties' order.
    pub seams: Vec<SideSeam>,
    /// One per attached edge with two faces, at G1 and up.
    pub flips: Vec<Flip>,
    /// Each face side that lies along a tied edge, with that edge (Fill splits the edge at the
    /// side's breaks). A corner face has one per tied side.
    pub on_edges: Vec<OnEdge>,
    /// A place where the sheet turns over on itself (module notes, What a fill tells); `None` where it
    /// does nowhere, and for an attachment, which is not asked.
    pub turned_over: Option<[f64; 3]>,
}

/// A side of a sheet face that lies along an edge of a tie's chain ([`AttachedSheet::on_edges`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OnEdge {
    /// The tie, by its place in the ties given.
    pub tie: usize,
    /// The face (index into [`AttachedSheet::faces`]).
    pub face: usize,
    /// Its side, numbered as [`SheetFace::sides`]: 0 `v = v₀`, 1 `u = u₁`, 2 `v = v₁`, 3 `u = u₀`.
    pub side: usize,
    /// The edge (index into the tie's target's edges).
    pub edge: usize,
}

/// The operation's name in its refusals.
const OP: &str = "tspline_attach::attached_sheet";
/// The kind a refusal of the cage's maths is declined with.
const KIND: &str = "tspline_attach";
/// The stations a sampled field is first interpolated at (one per control point, each at its
/// knots' Greville abscissa: `field::sample_sites`; more where the face needs them,
/// [`sampled_field`]).
const SAMPLED_STATIONS: usize = 16;
/// The degree of a sampled field's splines.
const SAMPLED_DEGREE: usize = 3;
/// How many times a sampled field's spans may be halved to bring it within the angle floor
/// ([`sampled_field`]): 13 spans to 208.
const SAMPLED_HALVINGS: usize = 4;
/// The stations each face's seam is measured at, its ends included.
const MEASURE_STATIONS: usize = 9;
/// The stations a corner face's seam is measured at, its ends included: twelfths, so its thirds
/// and its middle among them.
const CORNER_STATIONS: usize = 13;
/// The stations a thin band's least radius is measured at on each face inside it, along the side
/// and across, their ends included (module notes, Thin bands).
const BAND_STATIONS: [usize; 2] = [MEASURE_STATIONS, 5];
/// The stations along and across a cell's faces that the bend beside a rounded corner is measured at:
/// the tight bends lie close to the edge, so they are dense across.
const CORNER_BEND_STATIONS: [usize; 2] = [17, 65];
/// The stations each way over a square of the grid that the sheet's normals are compared at.
const TURNED_STATIONS: [usize; 2] = [17, 17];
/// The stations a sheet's faults are read at in each square of the grid ([`Built::faults`]): a sheet whose normal
/// turns by more than a right angle from one to the next is as bad as folded, whether or not it turns back.
const FAULT_STATIONS: [usize; 2] = [7, 7];

/// `ts` with `ties`, each a side of chart 0: [`attached_sheet_on`] with every chart 0. Runs within
/// the current cancel token ([`crate::cancel`]).
///
/// # Errors
/// As [`attached_sheet_on`].
pub fn attached_sheet(ts: &TSpline, ties: &[Tie<'_>]) -> Result<AttachedSheet> {
    let on: Vec<(usize, Tie<'_>)> = ties.iter().map(|t| (0, t.clone())).collect();
    attached_sheet_on(ts, &on)
}

/// `ts` with `ties`, each `(chart, tie)` a side of that chart (on a sheet of several charts, the
/// whole side of the sheet it lies on, named by any of its charts): see the module notes. Runs
/// within the current cancel token ([`crate::cancel`]).
///
/// The faces come in the order: the rest of each chart (the core, round its star squares), each
/// tie's strips along its side, the corner faces in the order of the charts, and the sheet's star
/// faces. On a sheet of one chart, the core (when the strips leave one), each tie's strips, then
/// the corner faces in [`solidcore_nurbs::tspline::attach::Pieces`]'s order.
///
/// # Errors
/// The refusals, each naming its cause: a closed chain, two chains that do not
/// meet at the corner of the sheet they share, a sheet that would wrap around the outside of a
/// corner, a side's weights still not positive past the halving bound (naming the side), an order
/// the cage cannot take; and the errors of the kernel calls and of the cage (a side of the sheet
/// that is a loop round a ring, a cage that would need refining across its joins). [`Error::Argument`]
/// for no ties, a side tied twice, an edge or face index past its list, a chain whose edges do not
/// join, a pin on an edge outside the chain or a face the edge does not bound, and G1 or G2 to an
/// edge no face uses.
pub fn attached_sheet_on(ts: &TSpline, ties: &[(usize, Tie<'_>)]) -> Result<AttachedSheet> {
    attached_sheet_with(ts, ties, &[])
}

/// [`attached_sheet_on`] with each tie's [`TieLayout`] (`layouts` one per tie, or none): its stops
/// and the kinks where the cross direction is the bisector (module notes). Closed and self-meeting
/// runs take closed chains, with or without a layout.
///
/// # Errors
/// As [`attached_sheet_on`], and: a closed or self-meeting run whose chain is open (naming the
/// side); [`Error::Argument`] for a layout count other than the ties' or none, a vertex past the
/// chain; the cage's refusal of a stop off the run, and the kernel's of stops out of order.
pub fn attached_sheet_with(
    ts: &TSpline,
    ties: &[(usize, Tie<'_>)],
    layouts: &[TieLayout],
) -> Result<AttachedSheet> {
    let tied: Vec<(usize, Tied<'_>)> = ties
        .iter()
        .map(|(c, t)| (*c, Tied::Edges(t.clone())))
        .collect();
    attached_sheet_tied(ts, &tied, layouts)
}

/// [`attached_sheet_with`] with ties of either source (module notes): a body's edges, as
/// [`Tie`], or sketch curves, as [`CurveTie`], at G0.
///
/// # Errors
/// As [`attached_sheet_with`], and for a side tied to curves: an order above G0 (naming the side:
/// no faces beside a curve), a run that goes round a loop (not built yet), curves whose chain
/// closes on itself (naming the side), curves that branch or leave a gap (in owned words naming
/// the curves by their places in [`CurveTie::curves`], as [`curve_chain`] answers), a piece's
/// interval that is not finite and increasing, a traced intersection curve, and pieces of one
/// curve that do not meet end to end ([`Error::Refused`], the kernel's).
pub fn attached_sheet_tied(
    ts: &TSpline,
    ties: &[(usize, Tied<'_>)],
    layouts: &[TieLayout],
) -> Result<AttachedSheet> {
    attached_sheet_ordered(ts, ties, layouts, &[])
}

/// One tie's orders per link of its chain:
/// `(link, order)`, the link an edge's place in [`Tie::chain`] or a curve's in
/// [`CurveTie::curves`], the order 0 (G0), 1 (G1) or 2 (G2). A link not listed takes the tie's
/// own order.
pub type EdgeOrders = Vec<(usize, usize)>;

/// [`attached_sheet_tied`] with an order per edge (`orders` one [`EdgeOrders`] per tie, or none;
/// module notes, Per-edge orders): a side may be tangent along some edges of its chain and only
/// touching along others. A tie whose links all take one order (every tie, with no `orders`) is
/// built exactly as [`attached_sheet_tied`] builds it. Every side is Spread
/// ([`attached_sheet_banded`] chooses per tie).
///
/// # Errors
/// As [`attached_sheet_tied`], and: [`Error::Argument`] for an order list count other than the
/// ties' or none, a link past the chain or listed twice; an order above G2 (naming the side); an
/// order above G0 on a link of curves (naming the side: no faces beside a curve).
pub fn attached_sheet_ordered(
    ts: &TSpline,
    ties: &[(usize, Tied<'_>)],
    layouts: &[TieLayout],
    orders: &[EdgeOrders],
) -> Result<AttachedSheet> {
    attached_sheet_banded(ts, ties, layouts, orders, &[])
}

/// [`attached_sheet_ordered`] with each tie's [`Band`] (`bands` one per tie, or none: every tie is
/// then Spread; module notes, Thin bands). A tie
/// whose sides are all Spread (every tie at G0 among them) is built as before, call for call.
///
/// # Errors
/// As [`attached_sheet_ordered`], and [`Error::Argument`] for a band count other than the ties' or
/// none, and a thin band's fraction outside [`BAND_LEAST`] to [`BAND_MOST`].
pub fn attached_sheet_banded(
    ts: &TSpline,
    ties: &[(usize, Tied<'_>)],
    layouts: &[TieLayout],
    orders: &[EdgeOrders],
    bands: &[Band],
) -> Result<AttachedSheet> {
    attached(ts, ties, layouts, orders, bands, Told::Attach)
}

/// [`attached_sheet_ordered`] as Fill and Replace attach their cages: the same sheet, and
/// other notes with it (`told`). A fill's says where the sheet bends tighter than a rounded corner of
/// its edges and where it turns over (module notes, What a fill tells); a replacement's says where it
/// turns over; neither says where the sheet's points lie back over the faces ([`SideSeam::turned_back`]).
///
/// # Errors
/// As [`attached_sheet_ordered`].
pub(crate) fn attached_sheet_of_start(
    ts: &TSpline,
    ties: &[(usize, Tied<'_>)],
    layouts: &[TieLayout],
    orders: &[EdgeOrders],
    told: Told,
) -> Result<AttachedSheet> {
    attached(ts, ties, layouts, orders, &[], told)
}

/// Whose sheet it is, for what its notes tell beside its seams' measures.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Told {
    /// Where the sheet's own points lie back over the faces ([`SideSeam::turned_back`]).
    Attach,
    /// What a fill tells (module notes).
    Fill,
    /// Where it turns over, as a fill's.
    Replace,
    /// Nothing more: a sheet made on the way to a fill's or a replacement's.
    Nothing,
}

/// The attachment ([`attached_sheet_banded`], [`attached_sheet_of_start`]): plain where that builds a sound
/// sheet, and else with its rows leaning where that sheet is clearly better (module notes, Plain or leaning).
fn attached(
    ts: &TSpline,
    ties: &[(usize, Tied<'_>)],
    layouts: &[TieLayout],
    orders: &[EdgeOrders],
    bands: &[Band],
    told: Told,
) -> Result<AttachedSheet> {
    let build = |way: Way| -> Result<Result<Built>> {
        let made = attached_with(ts, ties, layouts, orders, bands, told, way);
        cancelled()?;
        Ok(made)
    };
    let plain = match build(Way::Plain)? {
        Ok(plain) => plain,
        // the plain sheet's reason is told where none can be built
        Err(e) => return build(Way::Leaning)?.map(|b| b.sheet).map_err(|_| e),
    };
    let outline = if told == Told::Attach && flat(&plain.faces()?) {
        let touching: Vec<(usize, Tied<'_>)> = ties
            .iter()
            .map(|(chart, tie)| (*chart, tie.touching()))
            .collect();
        let made = attached_with(ts, &touching, layouts, &[], &[], Told::Nothing, Way::Plain);
        cancelled()?;
        // a sheet that cannot be measured is judged by the rest
        match made {
            Ok(b) => FlatOutline::of(&b.faces()?, &b.parts()).map_err(status)?,
            Err(_) => None,
        }
    } else {
        None
    };
    let mut faults = plain.faults(outline.as_ref())?;
    let mut best = plain;
    for way in [Way::Leaning, Way::Square] {
        // (no row of a fill or a replacement leans: the first is both)
        if faults.none() || (told != Told::Attach && way == Way::Square) {
            break;
        }
        // another sheet that cannot be built decides nothing
        let Ok(other) = build(way)? else { continue };
        let its = other.faults(outline.as_ref())?;
        if its.fewer_than(&faults) {
            (best, faults) = (other, its);
        }
    }
    Ok(best.sheet)
}

/// How a sheet's sides are made (module notes, Plain or leaning).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    /// Every row square to the edge beside a free end, and the joints and smooth vertices by length.
    Plain,
    /// The rows lean with the cage beside a free end, and the joints and smooth vertices lie where the speed
    /// is continuous.
    Leaning,
    /// The joints as [`Way::Leaning`], but the rows square, and the smooth vertices by length.
    Square,
}

/// A sheet as [`attached_with`] builds it.
struct Built {
    sheet: AttachedSheet,
    /// The net of each of its faces but the star faces, in its chart's parameters.
    nets: Vec<Net>,
    /// The chart of each of its faces but the star faces, which come last.
    charts: Vec<usize>,
}

impl Built {
    /// Every face's net.
    fn faces(&self) -> Result<Vec<Net>> {
        self.sheet
            .faces
            .iter()
            .map(|f| surface_from_nurbs(&f.surface).map_err(|e| assembling(e, None)))
            .collect()
    }

    /// What is wrong with it, its outline `outline` where it is flat.
    fn faults(&self, outline: Option<&FlatOutline>) -> Result<Faults> {
        let faces = self.faces()?;
        let sheet = &self.sheet;
        let refused = refused_by_the_check(&faces).map_err(status)?;
        let folded = refused
            || sheet_turned_over(
                &sheet.banded,
                &sheet.faces,
                (&self.nets, &self.charts),
                FAULT_STATIONS,
            )?
            .is_some();
        let missed = match outline {
            Some(o) => o.missed(&faces, &self.parts()).map_err(status)?,
            None => None,
        };
        let crease = if missed.is_some() {
            0.0
        } else {
            self.crease()?
        };
        Ok(Faults {
            folded,
            refused,
            missed,
            crease,
        })
    }

    /// The largest angle between the normals on the two sides of a line inside a chart: between two faces, or
    /// in one where its slope may jump.
    fn crease(&self) -> Result<f64> {
        let mut most = 0.0_f64;
        let made: Vec<_> = self
            .sheet
            .faces
            .iter()
            .zip(&self.nets)
            .zip(&self.charts)
            .collect();
        for &((f, net), chart) in &made {
            cancelled()?;
            most = most.max(crease_inside(net).map_err(status)?);
            for &((g, other), of) in &made {
                if of != chart {
                    continue;
                }
                let ([[_, s1], t], [[s0, _], v]) = (f.rect, g.rect);
                let ([s, [_, t1]], [u, [t0, _]]) = (f.rect, g.rect);
                for (across_s, at, meets, a, b) in
                    [(true, s1, s1 == s0, t, v), (false, t1, t1 == t0, s, u)]
                {
                    let along = [a[0].max(b[0]), a[1].min(b[1])];
                    if meets && along[0] < along[1] {
                        let angle = crease_between([net, other], across_s, at, along);
                        most = most.max(angle.map_err(status)?);
                    }
                }
            }
        }
        Ok(most)
    }

    /// The part of the sheet each face belongs to, turned one way: its chart, and each star face by itself.
    fn parts(&self) -> Vec<usize> {
        let most = self.charts.iter().max().map_or(0, |&c| c.saturating_add(1));
        (0..self.sheet.faces.len())
            .map(|k| {
                let star = most.saturating_add(k);
                self.charts.get(k).copied().unwrap_or(star)
            })
            .collect()
    }
}

/// The attachment, its sides made the way `way`.
fn attached_with(
    ts: &TSpline,
    ties: &[(usize, Tied<'_>)],
    layouts: &[TieLayout],
    orders: &[EdgeOrders],
    bands: &[Band],
    told: Told,
    way: Way,
) -> Result<Built> {
    let token = crate::cancel::current();
    let cancel = token.as_ref();
    let plain = way == Way::Plain;
    cancelled()?;
    if !layouts.is_empty() && layouts.len() != ties.len() {
        return Err(Error::Argument);
    }
    if !orders.is_empty() && orders.len() != ties.len() {
        return Err(Error::Argument);
    }
    if !bands.is_empty() && bands.len() != ties.len() {
        return Err(Error::Argument);
    }
    let sides = sides_of(ts, ties, orders)?;
    // each side's thin band: a Thin side above G0
    let mut thin: Vec<Option<f64>> = Vec::with_capacity(sides.len());
    for (i, &(_, _, order)) in sides.iter().enumerate() {
        thin.push(match bands.get(i).copied().unwrap_or(Band::Spread) {
            Band::Spread => None,
            Band::Thin(f) if (BAND_LEAST..=BAND_MOST).contains(&f) => (order > 0).then_some(f),
            Band::Thin(_) => return Err(Error::Argument),
        });
    }

    // 1. the cage (the saved one: a thin band's lines are added after its fit, step 5), and the
    // bands that fit its grid (which that fit leaves as it is)
    let (ruled, _) = ts.attach_rule_report(&sides).map_err(|e| cage(&e))?;
    let asked: Vec<RunBand> = sides
        .iter()
        .zip(&thin)
        .filter_map(|(&(c, s, k), f)| f.map(|f| (c, s, k, f)))
        .collect();
    let run_bands = ruled.bands_fitting(&sides, &asked).map_err(|e| cage(&e))?;

    // 2. the chains, the sides' orientation and split points, the corners. The chains meet the
    // grid the faces are cut from: the ruled cage's lines and the thin bands'
    let banded = |on: &TSpline| -> Result<TSpline> {
        on.banded_on(&sides, &run_bands)
            .map_err(|e| cage(&e))?
            .ok_or_else(|| {
                Error::Internal(format!(
                    "{OP}: a thin band no longer fits the grid it was checked on"
                ))
            })
    };
    let grid = if run_bands.is_empty() {
        ruled.clone()
    } else {
        banded(&ruled)?
    };
    let mut work = Vec::new();
    for (i, ((_, tie), &(chart, side, _))) in ties.iter().zip(&sides).enumerate() {
        cancelled()?;
        let run = ruled.sheet_run(chart, side).map_err(|e| cage(&e))?;
        let lines = grid.chart_lines(&run);
        let mut w = read_side(
            &ruled,
            tie,
            (run, lines),
            layouts.get(i),
            orders.get(i).map(Vec::as_slice),
        )?;
        w.band = run_bands
            .iter()
            .find(|&&(c, s, ..)| (c, s) == (chart, side))
            .map(|&(.., f)| f);
        work.push(w);
    }
    check_corners(ties, &work)?;

    // 3. the neighbours and their fields; with the exact ones' curves, where the chains' smooth
    // vertices meet their sides, and with that the sampled ones and every joint
    for (i, (_, tie)) in ties.iter().enumerate() {
        let ends = face_ends(&ruled, &work, i)?;
        let Some(w) = work.get_mut(i) else { continue };
        neighbours(&ruled, tie, w, cancel)?;
        // a fill's and a replacement's sheet is laid out by arc length (module notes, Smooth vertices)
        if told == Told::Attach && !w.run.closed && way == Way::Leaning {
            place_vertices(w, &ends)?;
        }
        sampled_fields(tie, w, plain)?;
        place_joints(w, plain)?;
        w.breaks = breakpoints(&w.splits, ends);
    }

    // 4. the targets: each side planned, each corner of two attached sides solved from both
    // plans, then each side's rows, their curves made one point where pieces meet
    let mut plans = Vec::new();
    let mut turned_back = Vec::new();
    for i in 0..work.len() {
        cancelled()?;
        let made = plan_of(&ruled, &work, i, (told, way), cancel);
        let w = work.get(i).ok_or(Error::Argument)?;
        let (plan, back) = made.map_err(|e| explained_err(w, e))?;
        plans.push(plan);
        turned_back.push(back);
    }
    let corners = solve_corners(&work, &plans, cancel)?;
    let mut targets = Vec::new();
    // what a fill's and a replacement's cage is fitted to (module notes, step 5)
    let mut to_fit = Vec::new();
    for ((plan, ends), w) in plans.iter().zip(&corners).zip(work.iter_mut()) {
        cancelled()?;
        let ends = [ends[0].as_ref(), ends[1].as_ref()];
        let met = |made: solidcore::Result<SideTargets>| -> solidcore::Result<SideTargets> {
            let mut t = made?;
            meet_at_vertices(&mut t.pieces)?;
            if let Some(k) = plan.wrap() {
                meet_at_wrap(&mut t.pieces, k)?;
            }
            Ok(t)
        };
        targets.push(met(side_rows(plan, ends, cancel)).map_err(|e| failed(w, e))?);
        if told != Told::Attach {
            to_fit.push(met(side_rows_unturned(plan, ends, cancel)).map_err(|e| failed(w, e))?);
        }
        w.wrap = plan.wrap();
    }

    // 5. the cage fit: the saved cage's (a thin side at G0), then, with a thin band, its lines
    // added and every order fitted inside it, each side's targets regrouped onto the banded faces
    let any_mixed = work.iter().any(mixed);
    let run_pieces: Vec<Vec<PieceOrder>> = targets
        .iter()
        .map(|t| t.pieces.iter().map(|p| (p.range, piece_order(p))).collect())
        .collect();
    let to_fit = if to_fit.is_empty() { &targets } else { &to_fit };
    let at_joints = told == Told::Attach && !plain;
    let saved = fit_cage(&ruled, &work, to_fit, true, at_joints)?;
    let (fitted, targets) = if run_bands.is_empty() {
        (saved.clone(), targets)
    } else {
        let banded = banded(&saved)?;
        let mut on_faces = Vec::with_capacity(targets.len());
        for (i, t) in targets.into_iter().enumerate() {
            let w = work.get(i).ok_or(Error::Argument)?;
            let breaks = breakpoints(&w.splits, face_ends(&banded, &work, i)?);
            let pieces = regrouped(&t.pieces, &breaks).map_err(|e| failed(w, e))?;
            on_faces.push(SideTargets { pieces, ..t });
        }
        (
            fit_cage(&banded, &work, &on_faces, false, at_joints)?,
            on_faces,
        )
    };

    // 6. the faces
    let mut made = Vec::new();
    for (w, t) in work.iter().zip(&targets) {
        cancelled()?;
        made.push(
            exact_faces(&fitted, &ruled, &sides, w, &t.pieces, cancel)
                .map_err(|e| explained_err(w, e))?,
        );
    }
    let (faces, nets, along, in_corner, charts) = assemble(&fitted, &sides, &work, &made)?;

    // 7. the seams, the bands and the flips, and what a fill tells
    let smooth = ts.degree().iter().all(|&p| p > 1);
    let tell = told == Told::Fill && smooth;
    let mut seams = Vec::new();
    let mut flips = Vec::new();
    for ((((((_, tie), w), on), t), m), back) in ties
        .iter()
        .zip(&work)
        .zip(&along)
        .zip(&targets)
        .zip(&made)
        .zip(turned_back)
    {
        cancelled()?;
        let (mut seam, mut f) = measure_side(tie, w, t, &faces, &nets, &in_corner, on, &m.eases)
            .map_err(|e| explained_err(w, e))?;
        seam.join_mismatch = m.join_mismatch;
        seam.turned_back = back;
        if tell {
            seam.tight_corners = tight_corners(w, &faces, &nets, on)?;
        }
        seam.band = band_seam(&ruled, &fitted, w, &nets, &charts)?;
        seams.push(seam);
        flips.append(&mut f);
    }
    // the saved cage's locks: a thin side's frame and edge rows (its first inner row is free)
    let lock_order = |w: &SideWork, k: usize| if w.band.is_some() { k.min(1) } else { k };
    let locked = if any_mixed {
        let lock_pieces: Vec<Vec<PieceOrder>> = work
            .iter()
            .zip(&run_pieces)
            .map(|(w, p)| p.iter().map(|&(r, k)| (r, lock_order(w, k))).collect())
            .collect();
        let runs: Vec<RunPieces<'_>> = work
            .iter()
            .zip(&lock_pieces)
            .map(|(w, p)| (w.run.chart, w.run.side, p.as_slice()))
            .collect();
        saved.locked_pieces_on(&runs)
    } else {
        let lock_sides: Vec<(usize, Side, usize)> = sides
            .iter()
            .zip(&work)
            .map(|(&(c, s, k), w)| (c, s, lock_order(w, k)))
            .collect();
        saved.try_locked_on(&lock_sides)
    };
    let on_edges = on_edges_of(&work, &along)?;
    let turned_over = if smooth && matches!(told, Told::Fill | Told::Replace) {
        sheet_turned_over(&fitted, &faces, (&nets, &charts), TURNED_STATIONS)?
    } else {
        None
    };
    let sheet = AttachedSheet {
        locked: locked.map_err(|e| cage(&e))?,
        cage: saved,
        banded: fitted,
        faces,
        seams,
        flips,
        on_edges,
        turned_over,
    };
    Ok(Built {
        sheet,
        nets,
        charts,
    })
}

/// Step 5's fit (module notes, Thin bands): the targets' jets at `cage`'s stations, and its locked
/// rows fitted to them, a side of one order as before and with an order per edge each column to
/// its depth. For the saved cage (`saved`), a side with a thin band at G0 only.
fn fit_cage(
    cage_in: &TSpline,
    work: &[SideWork],
    targets: &[SideTargets],
    saved: bool,
    at_joints: bool,
) -> Result<TSpline> {
    let mut jets = Vec::new();
    for (w, t) in work.iter().zip(targets) {
        jets.push(jets_of(cage_in, w, &t.pieces, at_joints).map_err(|e| explained_err(w, e))?);
    }
    let g0 = |w: &SideWork| saved && w.band.is_some();
    let fit_order = |w: &SideWork, k: usize| if g0(w) { 0 } else { k };
    let any_mixed = work.iter().any(|w| mixed(w) && !g0(w));
    if any_mixed {
        let run_pieces: Vec<Vec<PieceOrder>> = work
            .iter()
            .zip(targets)
            .map(|(w, t)| {
                t.pieces
                    .iter()
                    .map(|p| (p.range, fit_order(w, piece_order(p))))
                    .collect()
            })
            .collect();
        let fits: Vec<RunFitPieces<'_>> = work
            .iter()
            .zip(&jets)
            .zip(&run_pieces)
            .map(|((w, j), p)| (w.run.chart, w.run.side, p.as_slice(), j.as_slice()))
            .collect();
        cage_in.fit_sides_pieces_on(&fits).map_err(|e| cage(&e))
    } else {
        let fits: Vec<RunFit<'_>> = work
            .iter()
            .zip(&jets)
            .map(|(w, j)| (w.run.chart, w.run.side, fit_order(w, w.order), j.as_slice()))
            .collect();
        cage_in.fit_sides_on(&fits).map_err(|e| cage(&e))
    }
}

/// A thin side's band as built (module notes, Thin bands): its width and inner edge on the sheet
/// (`saved` the saved cage, whose first cell sets the band, `sheet` the cage the sheet is built
/// from) and the least principal radius over the faces inside it (`nets` with their `charts`).
fn band_seam(
    saved: &TSpline,
    sheet: &TSpline,
    w: &SideWork,
    nets: &[Net],
    charts: &[usize],
) -> Result<Option<BandSeam>> {
    let Some(fraction) = w.band else {
        return Ok(None);
    };
    let trace = saved
        .band_trace_on(sheet, (w.run.chart, w.side, w.order, fraction))
        .map_err(|e| cage(&e))?;
    let mut radius: Option<f64> = None;
    for (net, chart) in nets.iter().zip(charts) {
        for (c, rect) in &trace.rects {
            if c != chart {
                continue;
            }
            if let Some(r) = least_radius(net, *rect, BAND_STATIONS).map_err(status)? {
                radius = Some(radius.map_or(r, |x| x.min(r)));
            }
        }
    }
    Ok(Some(BandSeam {
        fraction,
        width: trace.width,
        radius,
        inner: trace.inner.iter().map(|p| [p.x, p.y, p.z]).collect(),
    }))
}

/// A net, a rectangle of its parameters, and whether the side runs along `u`.
type OverPart<'a> = (&'a Net, [[f64; 2]; 2], bool);

/// The faces along a side (`on`) as they lie over the part `[lo, hi]` of its run, each its net with
/// that part's rectangle in the net's parameters and whether the side runs along `u`.
fn over_part<'a>(
    w: &SideWork,
    faces: &[SheetFace],
    nets: &'a [Net],
    on: &[Along],
    [lo, hi]: [f64; 2],
) -> Result<Vec<OverPart<'a>>> {
    let mut out = Vec::new();
    for &(face, part, [r0, r1]) in on {
        let (a, b) = (r0.min(r1).max(lo), r0.max(r1).min(hi));
        if a >= b {
            continue;
        }
        let (Some(f), Some(net), Some(p)) =
            (faces.get(face), nets.get(face), w.run.parts.get(part))
        else {
            return Err(Error::Argument);
        };
        let (x, y) = (p.in_chart(a), p.in_chart(b));
        let along = [x.min(y), x.max(y)];
        let along_u = matches!(p.side, Side::T0 | Side::T1);
        let [s, t] = f.rect;
        let rect = if along_u { [along, t] } else { [s, along] };
        out.push((net, rect, along_u));
    }
    Ok(out)
}

/// `[along, across]` stations as a net's own, its side along `u` or `v`.
fn stations_of([along, across]: [usize; 2], along_u: bool) -> [usize; 2] {
    if along_u {
        [along, across]
    } else {
        [across, along]
    }
}

/// The side's rounded corners that lie inside one cell of the grid and beside which the sheet bends
/// tighter than they do (module notes, What a fill tells).
fn tight_corners(
    w: &SideWork,
    faces: &[SheetFace],
    nets: &[Net],
    on: &[Along],
) -> Result<Option<TightCorners>> {
    let mut found: Option<TightCorners> = None;
    for (e, s) in w.edges.iter().zip(w.splits.windows(2)) {
        let [a, b] = [s.first(), s.get(1)].map(|x| x.copied().unwrap_or(f64::NAN));
        // the cell that holds the edge: two neighbouring lines, neither inside it
        let Some([lo, hi]) = w.lines.windows(2).find_map(|l| match l {
            [x, y] if x.at <= a && b <= y.at => Some([x.at, y.at]),
            _ => None,
        }) else {
            continue;
        };
        let Some(corner) = rounded_corner(&e.curve).map_err(status)? else {
            continue;
        };
        cancelled()?;
        let mut bend: Option<f64> = None;
        for (net, rect, along_u) in over_part(w, faces, nets, on, [lo, hi])? {
            let stations = stations_of(CORNER_BEND_STATIONS, along_u);
            if let Some(r) = least_radius(net, rect, stations).map_err(status)? {
                bend = Some(bend.map_or(r, |x| x.min(r)));
            }
        }
        let Some(bend) = bend.filter(|&r| r < corner.radius) else {
            continue;
        };
        let count = found.map_or(0, |f| f.count).saturating_add(1);
        found = Some(match found {
            Some(f) if f.bend <= bend => TightCorners { count, ..f },
            _ => TightCorners {
                count,
                at: [corner.at.x, corner.at.y, corner.at.z],
                radius: corner.radius,
                bend,
            },
        });
    }
    Ok(found)
}

/// The first place where the sheet turns over (the kernel's `turned_over`), its faces read square by
/// square of their charts' grids (`charts` a chart per face; a star face, which has no net in its
/// chart, whole).
fn sheet_turned_over(
    sheet: &TSpline,
    faces: &[SheetFace],
    (nets, charts): (&[Net], &[usize]),
    stations: [usize; 2],
) -> Result<Option<[f64; 3]>> {
    let within = |lines: &[f64], [lo, hi]: [f64; 2]| -> Vec<f64> {
        let inside = lines.iter().copied().filter(|&x| lo < x && x < hi);
        std::iter::once(lo)
            .chain(inside)
            .chain(std::iter::once(hi))
            .collect()
    };
    for (k, f) in faces.iter().enumerate() {
        cancelled()?;
        let star;
        let (net, [across, up]) = if let (Some(net), Some(&c)) = (nets.get(k), charts.get(k)) {
            let mesh = sheet.chart_mesh(c).ok_or(Error::Argument)?;
            let [s, t] = f.rect;
            (net, [within(mesh.s_knots(), s), within(mesh.t_knots(), t)])
        } else {
            star = surface_from_nurbs(&f.surface).map_err(|e| assembling(e, None))?;
            (&star, f.rect.map(|r| r.to_vec()))
        };
        for s in across.windows(2) {
            for t in up.windows(2) {
                let (&[s0, s1], &[t0, t1]) = (s, t) else {
                    continue;
                };
                let rect = [[s0, s1], [t0, t1]];
                if let Some(p) = turned_over(net, rect, stations).map_err(status)? {
                    return Ok(Some([p.x, p.y, p.z]));
                }
            }
        }
    }
    Ok(None)
}

/// Each face side along a side tied to edges, with its edge ([`AttachedSheet::on_edges`]): the
/// link of the side's chain whose stretch between its vertices (`SideWork::splits`) holds the
/// face's interval of the run's parameter, and the face's side the run's part on its chart. Every
/// face along a side lies on one link: the side's breaks include the chain's vertices.
fn on_edges_of(work: &[SideWork], along: &[Vec<Along>]) -> Result<Vec<OnEdge>> {
    let mut out = Vec::new();
    for (tie, (w, on)) in work.iter().zip(along).enumerate() {
        for &(face, part, [r0, r1]) in on {
            let (lo, hi) = (r0.min(r1), r0.max(r1));
            let link = w
                .splits
                .windows(2)
                .position(|s| matches!(s, [a, b] if a.min(*b) <= lo && hi <= a.max(*b)))
                .ok_or_else(|| {
                    Error::Internal(format!(
                        "{OP}: a face along side {:?} on no link of its chain",
                        w.side
                    ))
                })?;
            let Some(Link::Edge(edge)) = w.edges.get(link).map(|e| e.link) else {
                continue;
            };
            let p = w.run.parts.get(part).ok_or(Error::Argument)?;
            let side = match p.side {
                Side::T0 => 0,
                Side::S1 => 1,
                Side::T1 => 2,
                Side::S0 => 3,
            };
            out.push(OnEdge {
                tie,
                face,
                side,
                edge,
            });
        }
    }
    Ok(out)
}

// ---- errors ---------------------------------------------------------------------------------

/// The cage's maths declined its input, in its words.
fn cage(e: &SplineError) -> Error {
    Error::Declined {
        kind: KIND,
        words: e.to_string(),
    }
}

/// A refusal by its reason.
fn refused(reason: &'static str) -> Error {
    Error::Refused {
        operation: OP,
        reason,
    }
}

/// [`Error::Cancelled`] once the current token is cancelled.
fn cancelled() -> Result<()> {
    if crate::cancel::is_cancelled() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

/// What a side's refusal names.
#[derive(Clone, Copy)]
enum Cause {
    /// Its chain is closed.
    Closed,
    /// Its chain is open, and its run goes round back to where it starts.
    Open,
    /// Its run is closed, its chain has several edges, and no stop names the anchor's vertex.
    Anchor,
    /// The ways round its closed chain read by distances and by vector areas disagree.
    Orientation,
    /// Its run goes from a sheet corner round to the same corner (not built yet).
    MeetsItself,
    /// Its order is above G2.
    Order,
    /// Its weights stay non-positive past the halving bound.
    Weights,
    /// It is tied to curves above G0: a curve has no faces beside it.
    NoFaces,
    /// Its chain of curves closes on itself.
    CurvesClosed,
    /// Its run goes round a loop, and its chain is of curves (not built yet).
    CurvesRound,
}

/// A refusal on a sheet of several charts (`chart` given) in owned words that name the chart too:
/// the static reasons name a side or a corner of its chart only.
fn charted(chart: Option<usize>, e: Error) -> Error {
    match (chart, e) {
        (Some(c), Error::Refused { reason, .. }) => Error::Declined {
            kind: KIND,
            words: format!("chart {c}: {reason}"),
        },
        (_, e) => e,
    }
}

/// A side's refusal, naming the side and the cause.
#[allow(clippy::too_many_lines)]
fn side_refusal(side: Side, cause: Cause) -> Error {
    refused(match (side, cause) {
        (Side::S0, Cause::Closed) => {
            "side S0: its chain of edges is closed; a side has two ends (Fill covers loops)"
        }
        (Side::S1, Cause::Closed) => {
            "side S1: its chain of edges is closed; a side has two ends (Fill covers loops)"
        }
        (Side::T0, Cause::Closed) => {
            "side T0: its chain of edges is closed; a side has two ends (Fill covers loops)"
        }
        (Side::T1, Cause::Closed) => {
            "side T1: its chain of edges is closed; a side has two ends (Fill covers loops)"
        }
        (Side::S0, Cause::Open) => {
            "side S0: it goes round the sheet back to where it starts, so its chain of edges must be a closed loop"
        }
        (Side::S1, Cause::Open) => {
            "side S1: it goes round the sheet back to where it starts, so its chain of edges must be a closed loop"
        }
        (Side::T0, Cause::Open) => {
            "side T0: it goes round the sheet back to where it starts, so its chain of edges must be a closed loop"
        }
        (Side::T1, Cause::Open) => {
            "side T1: it goes round the sheet back to where it starts, so its chain of edges must be a closed loop"
        }
        (Side::S0, Cause::Anchor) => {
            "side S0: it goes round a loop, so its chain of edges must start at the side's anchor: give the anchor's stop, naming the vertex it starts at"
        }
        (Side::S1, Cause::Anchor) => {
            "side S1: it goes round a loop, so its chain of edges must start at the side's anchor: give the anchor's stop, naming the vertex it starts at"
        }
        (Side::T0, Cause::Anchor) => {
            "side T0: it goes round a loop, so its chain of edges must start at the side's anchor: give the anchor's stop, naming the vertex it starts at"
        }
        (Side::T1, Cause::Anchor) => {
            "side T1: it goes round a loop, so its chain of edges must start at the side's anchor: give the anchor's stop, naming the vertex it starts at"
        }
        (Side::S0, Cause::Orientation) => {
            "side S0: which way it runs round its loop of edges is unclear (the sheet's side is far from the loop or turned against it): bring the side close to the loop"
        }
        (Side::S1, Cause::Orientation) => {
            "side S1: which way it runs round its loop of edges is unclear (the sheet's side is far from the loop or turned against it): bring the side close to the loop"
        }
        (Side::T0, Cause::Orientation) => {
            "side T0: which way it runs round its loop of edges is unclear (the sheet's side is far from the loop or turned against it): bring the side close to the loop"
        }
        (Side::T1, Cause::Orientation) => {
            "side T1: which way it runs round its loop of edges is unclear (the sheet's side is far from the loop or turned against it): bring the side close to the loop"
        }
        (Side::S0, Cause::MeetsItself) => {
            "side S0: it goes from a corner of the sheet round to the same corner, which is not built yet"
        }
        (Side::S1, Cause::MeetsItself) => {
            "side S1: it goes from a corner of the sheet round to the same corner, which is not built yet"
        }
        (Side::T0, Cause::MeetsItself) => {
            "side T0: it goes from a corner of the sheet round to the same corner, which is not built yet"
        }
        (Side::T1, Cause::MeetsItself) => {
            "side T1: it goes from a corner of the sheet round to the same corner, which is not built yet"
        }
        (Side::S0, Cause::Order) => "side S0: an order above G2 (G0 to G2)",
        (Side::S1, Cause::Order) => "side S1: an order above G2 (G0 to G2)",
        (Side::T0, Cause::Order) => "side T0: an order above G2 (G0 to G2)",
        (Side::T1, Cause::Order) => "side T1: an order above G2 (G0 to G2)",
        (Side::S0, Cause::Weights) => {
            "side S0: the sheet cannot follow the face beside the edge this closely here: the strip next to the side would need negative weights, however thin it is made. Tip: attach this side with a lower continuity (Tangent instead of Curvature, or Touch), or move the sheet's points next to the side so the sheet already turns the way that face does"
        }
        (Side::S1, Cause::Weights) => {
            "side S1: the sheet cannot follow the face beside the edge this closely here: the strip next to the side would need negative weights, however thin it is made. Tip: attach this side with a lower continuity (Tangent instead of Curvature, or Touch), or move the sheet's points next to the side so the sheet already turns the way that face does"
        }
        (Side::T0, Cause::Weights) => {
            "side T0: the sheet cannot follow the face beside the edge this closely here: the strip next to the side would need negative weights, however thin it is made. Tip: attach this side with a lower continuity (Tangent instead of Curvature, or Touch), or move the sheet's points next to the side so the sheet already turns the way that face does"
        }
        (Side::T1, Cause::Weights) => {
            "side T1: the sheet cannot follow the face beside the edge this closely here: the strip next to the side would need negative weights, however thin it is made. Tip: attach this side with a lower continuity (Tangent instead of Curvature, or Touch), or move the sheet's points next to the side so the sheet already turns the way that face does"
        }
        (Side::S0, Cause::NoFaces) => {
            "side S0: it is tied to sketch curves, which have no faces beside them: Tangent (G1) and Curvature (G2) need a body's edges; keep Touch (G0)"
        }
        (Side::S1, Cause::NoFaces) => {
            "side S1: it is tied to sketch curves, which have no faces beside them: Tangent (G1) and Curvature (G2) need a body's edges; keep Touch (G0)"
        }
        (Side::T0, Cause::NoFaces) => {
            "side T0: it is tied to sketch curves, which have no faces beside them: Tangent (G1) and Curvature (G2) need a body's edges; keep Touch (G0)"
        }
        (Side::T1, Cause::NoFaces) => {
            "side T1: it is tied to sketch curves, which have no faces beside them: Tangent (G1) and Curvature (G2) need a body's edges; keep Touch (G0)"
        }
        (Side::S0, Cause::CurvesClosed) => {
            "side S0: its chain of curves closes on itself, and a side has two ends: split the curve in its sketch"
        }
        (Side::S1, Cause::CurvesClosed) => {
            "side S1: its chain of curves closes on itself, and a side has two ends: split the curve in its sketch"
        }
        (Side::T0, Cause::CurvesClosed) => {
            "side T0: its chain of curves closes on itself, and a side has two ends: split the curve in its sketch"
        }
        (Side::T1, Cause::CurvesClosed) => {
            "side T1: its chain of curves closes on itself, and a side has two ends: split the curve in its sketch"
        }
        (Side::S0, Cause::CurvesRound) => {
            "side S0: it goes round a loop, which a chain of sketch curves does not follow yet"
        }
        (Side::S1, Cause::CurvesRound) => {
            "side S1: it goes round a loop, which a chain of sketch curves does not follow yet"
        }
        (Side::T0, Cause::CurvesRound) => {
            "side T0: it goes round a loop, which a chain of sketch curves does not follow yet"
        }
        (Side::T1, Cause::CurvesRound) => {
            "side T1: it goes round a loop, which a chain of sketch curves does not follow yet"
        }
    })
}

/// The refusal of a side whose free row runs along the edge ([`ROW_ALONG`]).
fn row_along(side: Side) -> &'static str {
    match side {
        Side::S0 => "side S0: the sheet's points beside the side run along the edge at a place, instead of away from it. Tip: move those points off the edge, into the sheet",
        Side::S1 => "side S1: the sheet's points beside the side run along the edge at a place, instead of away from it. Tip: move those points off the edge, into the sheet",
        Side::T0 => "side T0: the sheet's points beside the side run along the edge at a place, instead of away from it. Tip: move those points off the edge, into the sheet",
        Side::T1 => "side T1: the sheet's points beside the side run along the edge at a place, instead of away from it. Tip: move those points off the edge, into the sheet",
    }
}

/// A side's chain of curves that is no open chain ([`ChainBreak`]), in owned words naming the
/// curves by their places in [`CurveTie::curves`] (and the chart, on a sheet of several).
fn chain_break(side: Side, chart: Option<usize>, b: &ChainBreak) -> Error {
    let at = chart.map_or_else(String::new, |c| format!("chart {c}: "));
    let words = match b {
        ChainBreak::Gap {
            curves: [a, c],
            distance,
        } => format!(
            "{at}side {side:?}: curves {a} and {c} do not meet end to end ({distance} apart)"
        ),
        ChainBreak::Branch { curves } => format!(
            "{at}side {side:?}: the picked curves do not make one chain: curves {curves:?} meet at one point"
        ),
        ChainBreak::Closed => return charted(chart, side_refusal(side, Cause::CurvesClosed)),
        ChainBreak::Unreadable => return Error::Argument,
    };
    Error::Declined { kind: KIND, words }
}

/// The refusal of two chains that do not meet at the corner `[S side, T side]` of the sheet.
fn corner_refusal(corner: [Side; 2]) -> Error {
    refused(match corner {
        [Side::S0, Side::T0] => {
            "the chains of sides S0 and T0 do not meet at the corner of the sheet they share"
        }
        [Side::S1, Side::T0] => {
            "the chains of sides S1 and T0 do not meet at the corner of the sheet they share"
        }
        [Side::S0, Side::T1] => {
            "the chains of sides S0 and T1 do not meet at the corner of the sheet they share"
        }
        _ => "the chains of sides S1 and T1 do not meet at the corner of the sheet they share",
    })
}

/// The refusal of a sheet that would wrap around the outside of the convex corner
/// `[S side, T side]`, naming the corner and what to do instead.
fn wrap_refusal(corner: [Side; 2]) -> Error {
    refused(match corner {
        [Side::S0, Side::T0] => {
            "the sheet would wrap around the outside of the corner where sides S0 and T0 meet: attach one of the two sides with Touch (G0), or fill the corner"
        }
        [Side::S1, Side::T0] => {
            "the sheet would wrap around the outside of the corner where sides S1 and T0 meet: attach one of the two sides with Touch (G0), or fill the corner"
        }
        [Side::S0, Side::T1] => {
            "the sheet would wrap around the outside of the corner where sides S0 and T1 meet: attach one of the two sides with Touch (G0), or fill the corner"
        }
        _ => {
            "the sheet would wrap around the outside of the corner where sides S1 and T1 meet: attach one of the two sides with Touch (G0), or fill the corner"
        }
    })
}

/// A kernel refusal of one side's targets or faces: a wrap named with its corner (by the sides of
/// the
/// chart it lies in), the halving bound with the side (each told by its reason, the kernel's
/// constant), the rest as the kernel's.
fn side_error(w: &SideWork, e: SolidError) -> Error {
    charted(w.atlas.then_some(w.run.chart), side_error_in(w, e))
}

/// [`side_error`] without the chart.
fn side_error_in(w: &SideWork, e: SolidError) -> Error {
    let corner = |end: usize| {
        let part = if end == 0 {
            w.run.parts.first()
        } else {
            w.run.parts.last()
        };
        let across = w.run.ends.get(end).map_or(Side::S0, |x| x.1);
        corner_of(part.map_or(w.side, |p| p.side), across)
    };
    let named = match &e {
        SolidError::InvalidInput { reason, .. } if *reason == WRAP_START => {
            Some(wrap_refusal(corner(0)))
        }
        SolidError::InvalidInput { reason, .. } if *reason == WRAP_END => {
            Some(wrap_refusal(corner(1)))
        }
        SolidError::InvalidInput { reason, .. } if *reason == WEIGHT_BOUND => {
            Some(side_refusal(w.side, Cause::Weights))
        }
        SolidError::InvalidInput { reason, .. } if *reason == ROW_ALONG => {
            Some(refused(row_along(w.side)))
        }
        _ => None,
    };
    named.unwrap_or_else(|| failed(w, e))
}

/// A kernel error along a side as [`status`] types it, a bare status in words ([`explained`]).
fn failed(w: &SideWork, e: SolidError) -> Error {
    let words = e.to_string();
    explained(w, status(e), &words)
}

/// A kernel failure along a side that names no cause of its own (a bare status, which a user
/// cannot act on) in words naming the side (and its chart, on a sheet of several), with the
/// kernel's own words `detail` and a tip; any other error as it is.
fn explained(w: &SideWork, e: Error, detail: &str) -> Error {
    if !e.is_generic_kernel_failure() {
        return e;
    }
    let at = if w.atlas {
        format!("chart {}: ", w.run.chart)
    } else {
        String::new()
    };
    Error::Declined {
        kind: KIND,
        words: format!(
            "{at}side {:?}: the kernel could not build the sheet along this side ({detail}). Tip: attach the side with another continuity, or move the sheet's points next to the side nearer the edge; if it still fails, report it with the design",
            w.side
        ),
    }
}

/// [`explained`] with the error's own words as the detail.
fn explained_err(w: &SideWork, e: Error) -> Error {
    let words = e.to_string();
    explained(w, e, &words)
}

/// A kernel failure while the sheet's faces are put together (step 6's assembly, after every
/// side's faces are made): [`assembling`]'s words for an error already typed.
fn explained_at(e: Error, corner: Option<(usize, [Side; 2])>) -> Error {
    let words = e.to_string();
    told_at(e, corner, &words)
}

/// [`explained_at`] with the kernel's own words `words`.
fn told_at(e: Error, corner: Option<(usize, [Side; 2])>, words: &str) -> Error {
    if !e.is_generic_kernel_failure() {
        return e;
    }
    let at = match corner {
        Some((c, [s, t])) => {
            format!("the corner face of chart {c} where sides {s:?} and {t:?} meet")
        }
        None => "the sheet's faces".to_string(),
    };
    Error::Declined {
        kind: KIND,
        words: format!(
            "the kernel could not put together {at} ({words}). Tip: attach one of the sides with another continuity, or move the sheet's points near there; if it still fails, report it with the design"
        ),
    }
}

/// A kernel error while the sheet's faces are put together, typed ([`status`]) and, where it names
/// no cause of its own (a bare status, which a user cannot act on), told in words naming the
/// corner face (or the sheet's faces), with a tip, as a side's failures are ([`explained`]).
fn assembling(e: SolidError, corner: Option<(usize, [Side; 2])>) -> Error {
    let words = e.to_string();
    told_at(status(e), corner, &words)
}

/// A record the kernel's evaluator cannot read.
fn record(e: impl std::fmt::Display) -> Error {
    Error::Record(e.to_string())
}

// ---- the work per side ------------------------------------------------------------------

/// The face an attached edge continues: one of its uses.
struct Neighbour {
    /// The face (index into the target's faces).
    face: usize,
    /// Whether the use's loop runs along the edge's own direction.
    forward: bool,
    /// The use's pcurve as the record holds it.
    record: Curve2,
    /// The use's pcurve, as a 2D spline in the face's (u, v).
    pcurve: NurbsCurve,
    /// Whether a pin chose it.
    pinned: bool,
    /// The direction into the face across the edge at its middle (G1 and up).
    into: Vec3,
}

/// What a link of a side's chain is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Link {
    /// An edge (index into the target's edges).
    Edge(usize),
    /// A picked curve (index into [`CurveTie::curves`]).
    Curve(usize),
}

/// An end of a link of a side's chain: a record vertex of an edge chain's target (index into its
/// vertices), or a curve chain's point (its tolerance the tie's).
#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    Vertex(usize),
    Point([f64; 3]),
}

/// A link of a tie's chain as read: its place in the chain as the tie gives it (an edge chain's
/// order; a curve chain's order once put end to end), what it is, whether the chain runs along its
/// own direction, and its ends in the chain's direction.
#[derive(Clone, Copy)]
struct ChainLink {
    place: usize,
    link: Link,
    runs: bool,
    from: End,
    to: End,
}

/// One link (an edge or a curve) of a side's chain.
struct EdgeWork {
    /// The edge or curve.
    link: Link,
    /// Whether the edge's own direction runs with the side.
    with_side: bool,
    /// The edge's interval.
    interval: [f64; 2],
    /// The edge's curve on its interval, homogeneous with explicit weights.
    curve: NurbsCurve,
    /// Whether `curve` is a conic converted to its exact spline, whose parameter is the
    /// record's (the pcurves') only at its knots ([`chain::conic_angle`] maps it).
    conic: bool,
    /// The middle of the interval.
    middle: f64,
    /// The faces that use the edge, each once, in order (none for a curve).
    faces: Vec<usize>,
    /// The face continued (at G0, the first use, for measuring the gap).
    neighbour: Option<Neighbour>,
    /// The neighbour's field.
    field: Option<CrossField>,
    /// The field's parameter range over the edge.
    field_range: [f64; 2],
    /// Whether the field's parameter runs with the side.
    field_with_side: bool,
    /// Where the field's joints between the link's vertices meet the side, in the side's
    /// direction, each as `[s, u]`, the field's parameter and the side's (module notes, Places that
    /// are one).
    joints: Vec<[f64; 2]>,
    /// The distance within which two places on the link are one point: an edge's tolerance or its
    /// body's, the larger; a curve chain's tie tolerance.
    tolerance: f64,
    /// The link's order: its [`EdgeOrders`] entry, else the tie's.
    order: usize,
}

/// One tie as it is worked.
struct SideWork {
    /// The side of the run's name ([`SheetRun::side`]).
    side: Side,
    /// The side of the sheet: its run of chart sides, whose parameter the side's values are in.
    run: SheetRun,
    /// The side's highest order (the tie's, where every link takes it).
    order: usize,
    /// The edges, in the side's direction.
    edges: Vec<EdgeWork>,
    /// The chain's vertices by arc length, before they go on lines or, the smooth ones, where the
    /// chain's speed is continuous ([`place_vertices`]).
    placed: Vec<f64>,
    /// Which of the chain's vertices a layout's stop pins.
    pinned: Vec<usize>,
    /// Which of the chain's vertices the chain runs on through smoothly, placed by its speed
    /// ([`place_vertices`]).
    smooth: Vec<bool>,
    /// The side's parameter at the chain's vertices, its ends included (edges + 1 values).
    splits: Vec<f64>,
    /// The chain's ends and joints at those parameters.
    vertices: Vec<End>,
    /// The ends of the side's pieces: the splits and the corner faces' ends, in order.
    breaks: Vec<f64>,
    /// The lines of the grid the side's faces are cut from, along the side.
    lines: Vec<RunLine>,
    /// The chain's interior vertices as the pieces cut them: per part of the run (its chart and
    /// side), the chart's own values (module notes).
    cuts: Vec<((usize, Side), Vec<f64>)>,
    /// Whether the sheet has several charts, so its refusals name the chart.
    atlas: bool,
    /// Per vertex of the chain in the side's order (`splits`), the loop's G0 bisector where it is
    /// a kink ([`TieLayout::bisect`]).
    bisect: Vec<Option<Vec3>>,
    /// A closed run's `K` at its anchor, once its plan is made (module notes).
    wrap: Option<f64>,
    /// The side's thin band, its fraction of the first cell; `None` for a Spread side and a side
    /// at G0 (module notes, Thin bands).
    band: Option<f64>,
}

/// The order of the free row a side reads at `order` (module notes, Thin bands): a thin side's
/// first inner row at G1 and G2 alike (at G2 it is the tangent's handle, not a locked row), any
/// other side's row of its order.
fn free_order(w_band: Option<f64>, order: usize) -> usize {
    if w_band.is_some() {
        order.min(1)
    } else {
        order
    }
}

/// Whether a side's links differ in order (module notes, Per-edge orders).
fn mixed(w: &SideWork) -> bool {
    w.edges.iter().any(|e| e.order != w.order)
}

/// A target piece's order: its rows' count less one.
fn piece_order(p: &PieceTargets) -> usize {
    p.rows.len().saturating_sub(1)
}

/// The number of links a tie's chain has as the tie gives it.
fn links_of(t: &Tied<'_>) -> usize {
    match t {
        Tied::Edges(e) => e.chain.len(),
        Tied::Curves(c) => c.curves.len(),
    }
}

/// The order of the link at `place` (an edge's place in [`Tie::chain`], a curve's in
/// [`CurveTie::curves`]): its entry in `orders`, else the tie's.
fn link_order(t: &Tied<'_>, orders: Option<&[(usize, usize)]>, place: usize) -> usize {
    orders
        .and_then(|list| list.iter().find(|&&(i, _)| i == place))
        .map_or_else(|| t.order(), |&(_, k)| k)
}

/// The highest order of a tie's links.
fn top_order(t: &Tied<'_>, orders: Option<&[(usize, usize)]>) -> usize {
    (0..links_of(t))
        .map(|i| link_order(t, orders, i))
        .max()
        .unwrap_or_else(|| t.order())
}

/// The sides as `(chart, side, order)`, each named by its run (its lowest chart), its order the
/// highest of its links', refusing an order above G2 and (on curves) above G0, and a link order
/// past the chain or listed twice.
fn sides_of(
    ts: &TSpline,
    ties: &[(usize, Tied<'_>)],
    orders: &[EdgeOrders],
) -> Result<Vec<(usize, Side, usize)>> {
    let mut out: Vec<(usize, Side, usize)> = Vec::new();
    let atlas = ts.chart_count() > 1;
    for (i, (chart, t)) in ties.iter().enumerate() {
        let list = orders.get(i).map(Vec::as_slice);
        if let Some(list) = list {
            for (k, &(place, _)) in list.iter().enumerate() {
                if place >= links_of(t) || list.iter().take(k).any(|&(p, _)| p == place) {
                    return Err(Error::Argument);
                }
            }
        }
        let highest = list
            .into_iter()
            .flatten()
            .map(|&(_, k)| k)
            .fold(t.order(), usize::max);
        if highest > 2 {
            return Err(charted(
                atlas.then_some(*chart),
                side_refusal(t.side(), Cause::Order),
            ));
        }
        if highest > 0 && matches!(t, Tied::Curves(_)) {
            return Err(charted(
                atlas.then_some(*chart),
                side_refusal(t.side(), Cause::NoFaces),
            ));
        }
        let run = ts.sheet_run(*chart, t.side()).map_err(|e| cage(&e))?;
        if out.iter().any(|&(c, s, _)| (c, s) == (run.chart, run.side)) {
            return Err(Error::Argument);
        }
        out.push((run.chart, run.side, top_order(t, list)));
    }
    if out.is_empty() {
        return Err(Error::Argument);
    }
    Ok(out)
}

/// `u32` as an index.
fn index(i: u32) -> Result<usize> {
    usize::try_from(i).map_err(|_| Error::Argument)
}

/// A record vertex's point and tolerance.
fn vertex(target: &Brep, v: usize) -> Result<([f64; 3], f64)> {
    let x = target.vertices.get(v).ok_or(Error::Argument)?;
    Ok((x.point, x.tolerance))
}

/// The sheet's point on the side of `w`'s run at the parameter `u` along it.
fn side_point(ts: &TSpline, run: &SheetRun, u: f64) -> Result<[f64; 3]> {
    let p = ts.run_point(run, u).map_err(|e| cage(&e))?;
    Ok([p.x, p.y, p.z])
}

/// A circle or ellipse of the record on `interval` as its exact spline (`chain::conic_nurbs`).
fn conic(frame: &RecordFrame, radii: [f64; 2], interval: [f64; 2]) -> Result<(NurbsCurve, bool)> {
    let c = chain::conic_nurbs(
        Vec3::from(frame.origin),
        Vec3::from(frame.x_axis),
        Vec3::from(frame.y_axis),
        radii,
        interval,
    )
    .map_err(status)?;
    Ok((c, true))
}

/// An attached edge's refusal of a traced intersection curve.
const TRACED_EDGE: &str =
    "an attached edge on a traced intersection curve, which has no exact spline form";
/// An attached curve's refusal of a traced intersection curve.
const TRACED_CURVE: &str =
    "an attached curve that is a traced intersection curve, which has no exact spline form";

/// The edge's curve on its interval ([`record_curve`]): the one reading of a record edge as an
/// exact spline, which Fill's loop shares (`tspline_fill`).
pub(crate) fn edge_curve(target: &Brep, edge: &Edge) -> Result<(NurbsCurve, bool)> {
    let tolerance = edge.tolerance.max(target.tolerance);
    record_curve(edge.parameters(), edge.interval, tolerance, TRACED_EDGE)
}

/// A record curve on `[a, b]` as an exact homogeneous spline with explicit weights, and whether
/// it is a converted conic (its parameter then the record's only at its knots). An end one point
/// with a knot of the curve within `tolerance` is that knot (module notes, Places that are one), so
/// the curve's own range may end that far beside `[a, b]`. A traced intersection curve is refused in
/// the words `traced`.
fn record_curve(
    curve: &Curve,
    [a, b]: [f64; 2],
    tolerance: f64,
    traced: &'static str,
) -> Result<(NurbsCurve, bool)> {
    let spline = |knots: &[f64], pts: Vec<CPoint>| -> Result<NurbsCurve> {
        let p = knots
            .len()
            .checked_sub(pts.len() + 1)
            .ok_or(Error::Argument)?;
        NurbsCurve::new(pts, p, knots.to_vec()).map_err(status)
    };
    let whole = match curve {
        Curve::Spline { knots, points } => spline(
            knots.as_slice(),
            points
                .iter()
                .map(|&[x, y, z]| CPoint::new(x, y, z, 1.0))
                .collect(),
        )?,
        Curve::RationalSpline { knots, homogeneous } => spline(
            knots.as_slice(),
            homogeneous
                .iter()
                .map(|&[x, y, z, w]| CPoint::new(x, y, z, w))
                .collect(),
        )?,
        Curve::Polyline { points } => {
            // segment i spans [i, i + 1]: a degree-1 spline on the integers
            let mut knots = vec![0.0];
            for i in 0..points.len() {
                knots.push(i as f64);
            }
            knots.push(points.len().saturating_sub(1) as f64);
            spline(
                knots.as_slice(),
                points
                    .iter()
                    .map(|&[x, y, z]| CPoint::new(x, y, z, 1.0))
                    .collect(),
            )?
        }
        line @ Curve::Line { .. } => {
            // affine in its parameter: the segment between its points at the interval's ends
            let exact = ExactCurve::new(line)?;
            let (p, _) = exact.at([a, b], 0.0).ok_or(Error::Degenerate)?;
            let (q, _) = exact.at([a, b], 1.0).ok_or(Error::Degenerate)?;
            let line = NurbsCurve::new(
                vec![
                    CPoint::new(p.x, p.y, p.z, 1.0),
                    CPoint::new(q.x, q.y, q.z, 1.0),
                ],
                1,
                vec![a, a, b, b],
            )
            .map_err(status)?;
            return Ok((line, false));
        }
        Curve::Circle { frame, radius } => return conic(frame, [*radius, *radius], [a, b]),
        Curve::Ellipse { frame, radii } => return conic(frame, *radii, [a, b]),
        Curve::SurfaceIntersection { .. } => return Err(Error::Unsupported(traced)),
    };
    let [a, b] = chain::settled_range(&whole, [a, b], tolerance).map_err(status)?;
    let curve = if whole.param_bounds() == (a, b) {
        whole
    } else {
        whole.extract_seg(a, b).map_err(status)?
    };
    Ok((curve, false))
}

/// A pcurve as a 2D kernel spline (`x` = u, `y` = v).
pub(crate) fn pcurve_curve(c: &Curve2) -> Result<NurbsCurve> {
    let (knots, pts): (&Vec<f64>, Vec<CPoint>) = match c {
        Curve2::Spline { knots, points } => (
            knots,
            points
                .iter()
                .map(|&[u, v]| CPoint::new(u, v, 0.0, NOW))
                .collect(),
        ),
        Curve2::RationalSpline { knots, homogeneous } => (
            knots,
            homogeneous
                .iter()
                .map(|&[u, v, w]| CPoint::new(u, v, 0.0, w))
                .collect(),
        ),
    };
    let p = knots
        .len()
        .checked_sub(pts.len() + 1)
        .ok_or(Error::Argument)?;
    NurbsCurve::new(pts, p, knots.clone()).map_err(status)
}

/// The uses of `edge`: each one's face and oriented edge.
pub(crate) fn edge_uses<'b>(
    target: &'b Brep,
    edge: &Edge,
) -> Result<Vec<(usize, &'b OrientedEdge)>> {
    let mut out = Vec::new();
    for u in &edge.uses {
        let face = index(u.face)?;
        let (l, position) = (index(u.r#loop)?, index(u.position)?);
        let used = target
            .faces
            .get(face)
            .and_then(|f| f.loops.get(l))
            .and_then(|lp| match lp {
                Loop::Edges { edges } => edges.get(position),
                Loop::Vertex { .. } => None,
            })
            .ok_or(Error::Argument)?;
        out.push((face, used));
    }
    Ok(out)
}

/// An edge tie's chain as links: each edge with its record vertices in the chain's direction,
/// checked to join one to the next.
fn edge_links(tie: &Tie<'_>) -> Result<Vec<ChainLink>> {
    let target = tie.target;
    if tie.chain.is_empty() {
        return Err(Error::Argument);
    }
    let mut links = Vec::new();
    for (k, &(e, runs)) in tie.chain.iter().enumerate() {
        let edge = target.edges.get(e).ok_or(Error::Argument)?;
        let [a, b] = edge.vertices;
        let (a, b) = (index(a)?, index(b)?);
        let (from, to) = if runs { (a, b) } else { (b, a) };
        links.push(ChainLink {
            place: k,
            link: Link::Edge(e),
            runs,
            from: End::Vertex(from),
            to: End::Vertex(to),
        });
    }
    for pair in links.windows(2) {
        if let [x, y] = pair {
            if x.to != y.from {
                return Err(Error::Argument);
            }
        }
    }
    Ok(links)
}

/// The picked curves as one exact spline each, and each one's ends `[start, end]`.
type ReadCurves = (Vec<NurbsCurve>, Vec<[Vec3; 2]>);

/// A chain's links' splines by place, each with whether it is a converted conic (its parameter
/// the record's only at its knots); `None` where not made yet.
type ChainSplines = Vec<Option<(NurbsCurve, bool)>>;

/// The picked curves' order end to end ([`curve_chain`]): each curve's place in
/// [`CurveTie::curves`] and whether the chain runs along its own direction; or why they make no
/// open chain.
pub type CurveOrder = std::result::Result<Vec<(usize, bool)>, ChainBreak>;

/// Each picked curve of `tie` as one exact spline (its pieces read as record curves and joined,
/// `chain::join_pieces`) and its ends `[start, end]`.
fn read_curves(tie: &CurveTie) -> Result<ReadCurves> {
    if tie.curves.is_empty() {
        return Err(Error::Argument);
    }
    let mut made = Vec::new();
    let mut ends = Vec::new();
    for pieces in &tie.curves {
        cancelled()?;
        if pieces.is_empty() {
            return Err(Error::Argument);
        }
        let mut list = Vec::new();
        for (curve, [a, b]) in pieces {
            if !a.is_finite() || !b.is_finite() || a >= b {
                return Err(Error::Argument);
            }
            list.push(record_curve(curve, [*a, *b], tie.tolerance, TRACED_CURVE)?.0);
        }
        let joined = chain::join_pieces(list, tie.tolerance).map_err(status)?;
        let (lo, hi) = joined.param_bounds();
        let at = |t: f64, span: Span| -> Result<Vec3> {
            let d = joined.derivs(t, span, 0).map_err(status)?;
            d.first().copied().ok_or(Error::Degenerate)
        };
        ends.push([at(lo, Span::Left)?, at(hi, Span::Right)?]);
        made.push(joined);
    }
    Ok((made, ends))
}

/// The picked curves of `tie` put end to end (`chain::curve_order`; module notes): each curve's
/// place in [`CurveTie::curves`] and whether the chain runs along its own direction, from the
/// chain's start; or why they make no open chain, naming the curves. A side tied to curves reads
/// its chain by this, so a caller that names the curves its own way (by their sketches) can ask
/// first.
///
/// # Errors
/// A curve with no pieces, a piece's interval that is not finite and increasing, a traced
/// intersection curve, pieces of one curve that do not meet end to end (the kernel's).
pub fn curve_chain(tie: &CurveTie) -> Result<CurveOrder> {
    let (_, ends) = read_curves(tie)?;
    Ok(chain::curve_order(&ends, tie.tolerance))
}

/// A curve tie's chain as links, in the order the curves run end to end, with their splines by
/// place; a break of the chain refused by `refuse_break`.
fn curve_links(
    tie: &CurveTie,
    refuse_break: &dyn Fn(&ChainBreak) -> Error,
) -> Result<(Vec<ChainLink>, ChainSplines)> {
    let (made, ends) = read_curves(tie)?;
    let order = chain::curve_order(&ends, tie.tolerance).map_err(|b| refuse_break(&b))?;
    let point = |p: Vec3| End::Point([p.x, p.y, p.z]);
    let mut links = Vec::new();
    let mut curves = Vec::new();
    for (k, &(i, runs)) in order.iter().enumerate() {
        let (Some(&[a, b]), Some(c)) = (ends.get(i), made.get(i)) else {
            return Err(Error::Argument);
        };
        let (from, to) = if runs { (a, b) } else { (b, a) };
        links.push(ChainLink {
            place: k,
            link: Link::Curve(i),
            runs,
            from: point(from),
            to: point(to),
        });
        curves.push(Some((c.clone(), false)));
    }
    Ok((links, curves))
}

/// A chain end's point and tolerance: a record vertex's, or a curve chain's point with the tie's
/// tolerance.
fn end_place(tie: &Tied<'_>, end: End) -> Result<([f64; 3], f64)> {
    match (tie, end) {
        (Tied::Edges(t), End::Vertex(v)) => vertex(t.target, v),
        (Tied::Curves(c), End::Point(p)) => Ok((p, c.tolerance)),
        _ => Err(Error::Argument),
    }
}

/// Step 2 for one tie: its chain read, closed chains refused on an open run (and open ones on a
/// closed or self-meeting run), its edges in the side's direction (an open side's ends paired with
/// the chain's ends by the smaller sum of distances; a cycle's way round by `runs_with_cycle`,
/// module notes), and the chain's vertices placed on the side by arc length, proportional between
/// the layout's stops, on `lines`, the lines of the grid the faces are cut from, where they lie
/// beside one. A chain of curves is put end to end first (module notes); it is never closed, and a
/// closed run refuses it.
#[allow(clippy::too_many_lines)]
fn read_side(
    ts: &TSpline,
    tie: &Tied<'_>,
    (run, lines): (SheetRun, Vec<RunLine>),
    layout: Option<&TieLayout>,
    orders: Option<&[(usize, usize)]>,
) -> Result<SideWork> {
    let atlas = ts.chart_count() > 1;
    let side = tie.side();
    let refuse = |cause: Cause| charted(atlas.then_some(run.chart), side_refusal(side, cause));
    // each link with its ends in the chain's direction, and its place in the chain
    let (mut links, made) = match tie {
        Tied::Edges(t) => (edge_links(t)?, None),
        Tied::Curves(c) => {
            let (links, curves) =
                curve_links(c, &|b| chain_break(side, atlas.then_some(run.chart), b))?;
            (links, Some(curves))
        }
    };
    let (Some(&ChainLink { from: start, .. }), Some(&ChainLink { to: end, .. })) =
        (links.first(), links.last())
    else {
        return Err(Error::Argument);
    };
    // a run from a corner round to it is wired (module notes) but not built until its layout is
    if run.meets_itself() {
        return Err(refuse(Cause::MeetsItself));
    }
    let cycle = run.closed;
    if made.is_some() {
        if cycle {
            return Err(refuse(Cause::CurvesRound));
        }
    } else if (start == end) != cycle {
        let cause = if start == end {
            Cause::Closed
        } else {
            Cause::Open
        };
        return Err(refuse(cause));
    }
    let [lo, hi] = run.range();
    let n = links.len();
    // the layout's stops read on the run, and its kinks, by the chain's vertices as given
    let mut stops: Vec<(usize, f64)> = Vec::new();
    let mut kinks: Vec<(usize, Vec3)> = Vec::new();
    if let Some(layout) = layout {
        for &(i, stop) in &layout.stops {
            if i > n {
                return Err(Error::Argument);
            }
            let u = ts
                .run_stops(&run, &[stop])
                .map_err(|e| cage(&e))?
                .first()
                .copied()
                .ok_or(Error::Argument)?;
            stops.push((i, u));
        }
        for &(i, b) in &layout.bisect {
            if i > n {
                return Err(Error::Argument);
            }
            kinks.push((i, Vec3::from(b)));
        }
    }
    // a closed chain turned to start at the anchor's vertex, which a stop names (module notes); a
    // chain of one edge has no other vertex to start at
    if cycle {
        let anchor = stops
            .iter()
            .find(|&&(_, u)| u == lo || u == hi)
            .map(|&(i, _)| i);
        let shift = match anchor {
            Some(i) => i.checked_rem(n).ok_or(Error::Argument)?,
            None if n == 1 => 0,
            None => return Err(refuse(Cause::Anchor)),
        };
        if shift > 0 {
            links = links
                .iter()
                .skip(shift)
                .chain(links.iter().take(shift))
                .copied()
                .collect();
            let moved = |i: usize| (i + n - shift).checked_rem(n).ok_or(Error::Argument);
            for (i, _) in &mut stops {
                *i = moved(*i)?;
            }
            for (i, _) in &mut kinks {
                *i = moved(*i)?;
            }
        }
    }
    // a cycle's way round, from its edges' curves (module notes); an open side's ends paired with
    // the chain's ends. `curves` are by the links' places in the chain as the tie gives it.
    let (with_chain, mut curves) = match (tie, made) {
        (Tied::Edges(t), _) if cycle => {
            let mut curves: ChainSplines = t.chain.iter().map(|_| None).collect();
            for l in &links {
                let Link::Edge(e) = l.link else {
                    return Err(Error::Argument);
                };
                let edge = t.target.edges.get(e).ok_or(Error::Argument)?;
                if let Some(slot) = curves.get_mut(l.place) {
                    *slot = Some(edge_curve(t.target, edge)?);
                }
            }
            let Some(with_chain) = cycle_runs_with_chain(ts, &run, &links, &curves)? else {
                return Err(refuse(Cause::Orientation));
            };
            (with_chain, curves)
        }
        (_, made) => {
            let (p0, p1) = (side_point(ts, &run, lo)?, side_point(ts, &run, hi)?);
            let ((c0, _), (c1, _)) = (end_place(tie, start)?, end_place(tie, end)?);
            let with_chain = chain::runs_with_chain(
                [Vec3::from(p0), Vec3::from(p1)],
                [Vec3::from(c0), Vec3::from(c1)],
            );
            let curves = made.unwrap_or_else(|| links.iter().map(|_| None).collect());
            (with_chain, curves)
        }
    };
    if !with_chain {
        links.reverse();
    }
    // the edges (or curves) and their splines
    let mut edges = Vec::new();
    let mut vertices = Vec::new();
    for l in &links {
        let (first, last) = if with_chain {
            (l.from, l.to)
        } else {
            (l.to, l.from)
        };
        if vertices.is_empty() {
            vertices.push(first);
        }
        vertices.push(last);
        let (interval, curve, is_conic, faces, tolerance) = match (tie, l.link) {
            (Tied::Edges(t), Link::Edge(e)) => {
                let edge = t.target.edges.get(e).ok_or(Error::Argument)?;
                let (curve, is_conic) = match curves.get_mut(l.place).and_then(Option::take) {
                    Some(made) => made,
                    None => edge_curve(t.target, edge)?,
                };
                let mut faces: Vec<usize> = edge
                    .uses
                    .iter()
                    .map(|u| index(u.face))
                    .collect::<Result<_>>()?;
                faces.sort_unstable();
                faces.dedup();
                let tolerance = edge.tolerance.max(t.target.tolerance);
                (edge.interval, curve, is_conic, faces, tolerance)
            }
            (Tied::Curves(c), Link::Curve(_)) => {
                let (curve, is_conic) = curves
                    .get_mut(l.place)
                    .and_then(Option::take)
                    .ok_or(Error::Argument)?;
                let (a, b) = curve.param_bounds();
                ([a, b], curve, is_conic, Vec::new(), c.tolerance)
            }
            _ => return Err(Error::Argument),
        };
        let [a, b] = interval;
        // an edge's order by its place in the tie's chain, a curve's by its place in the tie's
        // curves (`EdgeOrders`)
        let key = match l.link {
            Link::Edge(_) => l.place,
            Link::Curve(c) => c,
        };
        let field_range = range_of_curve(&curve);
        edges.push(EdgeWork {
            order: link_order(tie, orders, key),
            link: l.link,
            with_side: l.runs == with_chain,
            interval,
            curve,
            conic: is_conic,
            middle: params::mid(a, b),
            faces,
            neighbour: None,
            field: None,
            field_range,
            field_with_side: l.runs == with_chain,
            joints: Vec::new(),
            tolerance,
        });
    }
    // the layout's vertices in the side's order: the chain's vertex `i` is the side's `i`, or
    // `n - i` where the side runs against the chain
    let in_side = |i: usize| if with_chain { i } else { n - i };
    let mut bisect: Vec<Option<Vec3>> = vec![None; n + 1];
    for &(i, b) in &kinks {
        let k = in_side(i);
        if let Some(slot) = bisect.get_mut(k) {
            *slot = Some(b);
        }
        // a cycle's anchor is the side's start and its end
        if cycle && (k == 0 || k == n) {
            if let Some(slot) = bisect.get_mut(n - k) {
                *slot = Some(b);
            }
        }
    }
    let mut pins: Vec<(usize, f64)> = Vec::new();
    for &(i, u) in &stops {
        let k = in_side(i);
        // on a cycle the anchor's stop is the side's start (or, read at its end, its end)
        let k = if cycle && k == n && u == lo { 0 } else { k };
        let k = if cycle && k == 0 && u == hi { n } else { k };
        pins.push((k, u));
    }
    pins.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let splines: Vec<&NurbsCurve> = edges.iter().map(|e| &e.curve).collect();
    let placed = chain::split_points_pinned(&splines, [lo, hi], &pins).map_err(status)?;
    let at: Vec<f64> = lines.iter().map(|l| l.at).collect();
    let (splits, cuts) = cut_at(&run, &chain::settled(&placed, &at), &lines);
    Ok(SideWork {
        side: run.side,
        atlas,
        run,
        order: top_order(tie, orders),
        edges,
        smooth: vec![false; placed.len()],
        pinned: pins.iter().map(|p| p.0).collect(),
        placed,
        splits,
        vertices,
        breaks: Vec::new(),
        lines,
        cuts,
        bisect,
        wrap: None,
        band: None,
    })
}

/// The fractions of each edge a cycle's way round is read at (module notes).
const EIGHTHS: [f64; 8] = [0.0, 0.125, 0.25, 0.375, 0.5, 0.625, 0.75, 0.875];

/// Which way a closed chain runs round its cycle side (module notes): the chain's points at
/// [`EIGHTHS`] of each edge, in the chain's order and the other way round, against the side's
/// points where the split puts them each way, compared by the kernel's `runs_with_cycle`, and
/// the two loops' turning, compared by `cycles_turn_alike`. `None` when the two disagree.
/// `links` are in the chain's order from its anchor; `curves` their curves by place.
fn cycle_runs_with_chain(
    ts: &TSpline,
    run: &SheetRun,
    links: &[ChainLink],
    curves: &[Option<(NurbsCurve, bool)>],
) -> Result<Option<bool>> {
    let [lo, hi] = run.range();
    let list: Vec<&NurbsCurve> = links
        .iter()
        .map(|l| {
            curves
                .get(l.place)
                .and_then(|c| c.as_ref())
                .map(|(c, _)| c)
                .ok_or(Error::Argument)
        })
        .collect::<Result<_>>()?;
    let back: Vec<&NurbsCurve> = list.iter().rev().copied().collect();
    let placed = [
        chain::split_points(&list, [lo, hi]).map_err(status)?,
        chain::split_points(&back, [lo, hi]).map_err(status)?,
    ];
    let mut points: [(Vec<Vec3>, Vec<Vec3>); 2] = Default::default();
    let n = links.len();
    for (way, (placed, (side, chain_points))) in placed.iter().zip(points.iter_mut()).enumerate() {
        for i in 0..n {
            // the edge the side meets `i`-th this way round, and whether it runs with the side
            let k = if way == 0 { i } else { n - 1 - i };
            let (Some(&ChainLink { runs, .. }), Some(curve), Some(&u0), Some(&u1)) =
                (links.get(k), list.get(k), placed.get(i), placed.get(i + 1))
            else {
                return Err(Error::Argument);
            };
            let along = runs == (way == 0);
            let (a, b) = curve.param_bounds();
            for q in EIGHTHS {
                let t = if along {
                    params::lerp(a, b, q)
                } else {
                    params::lerp(b, a, q)
                };
                let at = curve.derivs(t, Span::Left, 0).map_err(status)?;
                let p = at.first().copied().ok_or(Error::Degenerate)?;
                chain_points.push(p);
                side.push(Vec3::from(side_point(ts, run, params::lerp(u0, u1, q))?));
            }
        }
    }
    let [(sf, cf), (sb, cb)] = &points;
    let by_distance = chain::runs_with_cycle(sf, cf, sb, cb);
    Ok(match chain::cycles_turn_alike(sf, cf) {
        Some(by_area) if by_area != by_distance => None,
        _ => Some(by_distance),
    })
}

/// Split points per part of a run, keyed by `(chart, side)`, in that chart's own values.
type PartCuts = Vec<((usize, Side), Vec<f64>)>;

/// The chain's vertices `placed` on a run (its ends first and last, each other one on the line it is
/// one place with) as the pieces cut them (module notes): each interior vertex on its line of
/// `lines`, or mapped once to the chart value of the part that holds it. A line at a
/// part's end is a join, where the run's strips are cut anyway; any other vertex is a cut at its
/// chart value, and goes back to the run's parameter from that value, so the side's breaks are the
/// values its faces are cut at. With the cuts per part, in the chart's own values. On a sheet of
/// one chart every map is the identity.
fn cut_at(run: &SheetRun, placed: &[f64], lines: &[RunLine]) -> (Vec<f64>, PartCuts) {
    let last = placed.len().saturating_sub(1);
    let mut splits = Vec::with_capacity(placed.len());
    let mut cuts: PartCuts = Vec::new();
    for (k, &u) in placed.iter().enumerate() {
        let on = lines.iter().find(|l| l.at == u);
        let part = match on {
            Some(l) => run.parts.get(l.part),
            None => run.part_at(u),
        };
        let Some(part) = part.filter(|_| k != 0 && k != last) else {
            splits.push(u);
            continue;
        };
        let w = on.map_or_else(|| part.in_chart(u), |l| l.value);
        if part.along.contains(&w) {
            splits.push(u);
            continue;
        }
        let key = (part.chart, part.side);
        match cuts.iter_mut().find(|(c, _)| *c == key) {
            Some((_, list)) => list.push(w),
            None => cuts.push((key, vec![w])),
        }
        splits.push(part.in_run(w));
    }
    (splits, cuts)
}

/// The corner `[S side, T side]` of two adjacent sides.
fn corner_of(a: Side, b: Side) -> [Side; 2] {
    match a {
        Side::S0 | Side::S1 => [a, b],
        Side::T0 | Side::T1 => [b, a],
    }
}

/// The side of a run's part at its start (`end` 0) or its end (1): the side the sheet corner there
/// is a corner of, with the run's `ends` side across it.
fn end_part(run: &SheetRun, end: usize) -> Option<&RunPart> {
    if end == 0 {
        run.parts.first()
    } else {
        run.parts.last()
    }
}

/// The corner at the end `end` (0 its start, 1 its end) of work `i`'s run where another attached
/// run ends too, or the same run at its other end (a run meeting itself, module notes): that run
/// (an index into `work`) and which of its ends it is. The corner is a sheet corner, a corner of
/// one chart between the two runs' parts there.
fn corner_at(work: &[SideWork], i: usize, end: usize) -> Option<(usize, usize)> {
    let w = work.get(i)?;
    let (c, across) = *w.run.ends.get(end)?;
    let own = end_part(&w.run, end)?.side;
    work.iter().enumerate().find_map(|(j, o)| {
        if j == i && !o.run.meets_itself() {
            return None;
        }
        o.run.part_of(c, across)?;
        let f = o.run.ends.iter().position(|&x| x == (c, own))?;
        if (j, f) == (i, end) {
            return None;
        }
        Some((j, f))
    })
}

/// The corner `[S side, T side]` of the chart at the end `end` of a run, and that chart.
fn corner_name(run: &SheetRun, end: usize) -> Option<(usize, [Side; 2])> {
    let (c, across) = *run.ends.get(end)?;
    Some((c, corner_of(end_part(run, end)?.side, across)))
}

/// The end of a side's chain at its start (`end` 0) or its end.
fn chain_end(w: &SideWork, end: usize) -> Option<End> {
    if end == 0 {
        w.vertices.first().copied()
    } else {
        w.vertices.last().copied()
    }
}

/// Every two attached sides that share a sheet corner have chains that meet there: one vertex,
/// or two ends within the larger of their tolerances (a curve chain's end with its tie's).
fn check_corners(ties: &[(usize, Tied<'_>)], work: &[SideWork]) -> Result<()> {
    for i in 0..work.len() {
        for end in 0..2 {
            let Some((j, f)) = corner_at(work, i, end) else {
                continue;
            };
            if j < i {
                continue;
            }
            let (Some((_, ta)), Some((_, tb)), Some(a), Some(b)) =
                (ties.get(i), ties.get(j), work.get(i), work.get(j))
            else {
                return Err(Error::Argument);
            };
            let (Some(va), Some(vb)) = (chain_end(a, end), chain_end(b, f)) else {
                return Err(Error::Argument);
            };
            if let (Tied::Edges(x), Tied::Edges(y), End::Vertex(p), End::Vertex(q)) =
                (ta, tb, va, vb)
            {
                if std::ptr::eq(x.target, y.target) && p == q {
                    continue;
                }
            }
            let ((pa, toa), (pb, tob)) = (end_place(ta, va)?, end_place(tb, vb)?);
            if !crate::measure::points_meet(pa, pb, toa.max(tob))? {
                let (c, name) = corner_name(&a.run, end).unwrap_or((0, [Side::S0, Side::T0]));
                return Err(charted(a.atlas.then_some(c), corner_refusal(name)));
            }
        }
    }
    Ok(())
}

/// Where faces along a side end whatever its chain: its run's join points (a strip lies in one chart),
/// and, where the run ends at a corner with another attached side, the end of that side's strip across
/// it (where the corner face ends along this side); increasing.
fn face_ends(ts: &TSpline, work: &[SideWork], i: usize) -> Result<Vec<f64>> {
    let w = work.get(i).ok_or(Error::Argument)?;
    let [lo, hi] = w.run.range();
    let mut out = w.run.joins();
    for end in 0..2 {
        if corner_at(work, i, end).is_none() {
            continue;
        }
        let (Some(&(c, across)), Some(part)) = (w.run.ends.get(end), end_part(&w.run, end)) else {
            continue;
        };
        out.push(part.in_run(ts.first_span(c, across).map_err(|e| cage(&e))?));
    }
    out.retain(|&x| lo < x && x < hi);
    out.sort_by(f64::total_cmp);
    out.dedup();
    Ok(out)
}

/// The ends of a side's pieces: its split points and where its faces end besides ([`face_ends`]).
fn breakpoints(splits: &[f64], face_ends: Vec<f64>) -> Vec<f64> {
    let mut out = splits.to_vec();
    out.extend(face_ends);
    out.sort_by(f64::total_cmp);
    out.dedup();
    out
}

// ---- step 3: the neighbours and their fields ----------------------------------------------

/// The direction into `face` across the pcurve `pc` at `t` (its loop running along the edge
/// when `forward`): the face lies left of its loop in its (u, v).
pub(crate) fn into_face(face: &Face, pc: &NurbsCurve, forward: bool, t: f64) -> Result<Vec3> {
    let (_, hi) = pc.param_bounds();
    let span = if t >= hi { Span::Right } else { Span::Left };
    let d = pc.derivs(t, span, 1).map_err(status)?;
    let (Some(p), Some(c1)) = (d.first(), d.get(1)) else {
        return Err(Error::Degenerate);
    };
    let exact = ExactSurface::new(face.parameters()).map_err(record)?;
    let (_, su, sv) = exact.derivs(p.x, p.y).ok_or(Error::Degenerate)?;
    Ok(field::into_face(
        Vec3::from(su),
        Vec3::from(sv),
        [c1.x, c1.y],
        forward,
    ))
}

/// Step 3 for one tie: each edge's neighbour (G0: its first use, for the gap; G1 and up: a
/// pin's face, else the use whose continuation is nearest the free row's direction) and its
/// field.
fn neighbours(
    ts: &TSpline,
    tie: &Tied<'_>,
    w: &mut SideWork,
    cancel: Option<&CancelToken>,
) -> Result<()> {
    let Tied::Edges(tie) = tie else {
        // a curve has no face: its field is the curve alone, as at G0 on an edge (a tie above G0
        // was refused before anything was built)
        for ew in &mut w.edges {
            cancelled()?;
            ew.field = Some(CrossField {
                kind: FieldKind::None,
                e: ew.curve.clone(),
                n_u: None,
                n_uu: None,
                n_us: None,
                analytic: false,
            });
        }
        return Ok(());
    };
    let target = tie.target;
    if tie
        .pins
        .iter()
        .any(|&(e, _)| !w.edges.iter().any(|x| x.link == Link::Edge(e)))
    {
        return Err(Error::Argument);
    }
    let (chart, side, band) = (w.run.chart, w.side, w.band);
    for (i, ew) in w.edges.iter_mut().enumerate() {
        cancelled()?;
        // each edge at its own order (module notes, Per-edge orders)
        let order = ew.order;
        let Link::Edge(edge_at) = ew.link else {
            return Err(Error::Argument);
        };
        let edge = target.edges.get(edge_at).ok_or(Error::Argument)?;
        let uses = edge_uses(target, edge)?;
        let pin = tie
            .pins
            .iter()
            .find(|&&(e, _)| e == edge_at)
            .map(|&(_, f)| f);
        if let Some(f) = pin {
            if !uses.iter().any(|&(face, _)| face == f) {
                return Err(Error::Argument);
            }
        }
        if order == 0 {
            let first = uses
                .iter()
                .find(|&&(face, _)| pin.is_none_or(|p| p == face));
            ew.neighbour = match first {
                Some(&(face, used)) => Some(Neighbour {
                    face,
                    forward: used.forward,
                    record: (*used.pcurve).clone(),
                    pcurve: pcurve_curve(&used.pcurve)?,
                    pinned: pin.is_some(),
                    into: Vec3::ZERO,
                }),
                None => None,
            };
            ew.field = Some(CrossField {
                kind: FieldKind::None,
                e: ew.curve.clone(),
                n_u: None,
                n_uu: None,
                n_us: None,
                analytic: false,
            });
            continue;
        }
        let (Some(&u0), Some(&u1)) = (w.splits.get(i), w.splits.get(i + 1)) else {
            return Err(Error::Argument);
        };
        let free = Vec3::from(
            ts.free_direction_on(chart, side, free_order(band, order), params::mid(u0, u1))
                .map_err(|e| cage(&e))?,
        );
        let mut best: Option<(f64, Neighbour)> = None;
        for &(face, used) in &uses {
            if pin.is_some_and(|p| p != face) {
                continue;
            }
            let f = target.faces.get(face).ok_or(Error::Argument)?;
            let pcurve = pcurve_curve(&used.pcurve)?;
            let into = into_face(f, &pcurve, used.forward, ew.middle)?;
            // the sheet continues the face whose way in is farthest from the sheet's own
            let angle = angle_between_deg(free, into);
            if best.as_ref().is_none_or(|(a, _)| angle > *a) {
                best = Some((
                    angle,
                    Neighbour {
                        face,
                        forward: used.forward,
                        record: (*used.pcurve).clone(),
                        pcurve,
                        pinned: pin.is_some(),
                        into,
                    },
                ));
            }
        }
        let Some((_, n)) = best else {
            return Err(Error::Argument);
        };
        let face = target.faces.get(n.face).ok_or(Error::Argument)?;
        if let Some((f, range, with_side)) = exact_field(face, ew, &n, order, cancel)? {
            ew.field_range = range;
            ew.field_with_side = with_side;
            ew.field = Some(f);
        }
        ew.neighbour = Some(n);
    }
    Ok(())
}

/// The vertices the chain of `w` runs on through smoothly, between edges of one order, placed where its
/// speed along the side is continuous (`chain::vertex_places`; module notes, Smooth vertices), and with
/// them the side's cuts. `ends` is where faces along the side end besides ([`face_ends`]). A chain with
/// no such vertex keeps its places. The exact fields are read, whose curves the strips take; any other
/// edge's strip takes the edge's own.
fn place_vertices(w: &mut SideWork, ends: &[f64]) -> Result<()> {
    let along: Vec<chain::Along<'_>> = w
        .edges
        .iter()
        .map(|ew| {
            let [a, b] = ew.field_range;
            chain::Along {
                curve: ew.field.as_ref().map_or(&ew.curve, |f| &f.e),
                ends: if ew.field_with_side { [a, b] } else { [b, a] },
            }
        })
        .collect();
    let mut smooth = vec![false; w.splits.len()];
    for (k, (a, b)) in along.iter().zip(along.iter().skip(1)).enumerate() {
        let k = k + 1;
        let one_order = matches!((w.edges.get(k - 1), w.edges.get(k)), (Some(x), Some(y)) if x.order == y.order);
        let free = w.bisect.get(k).is_some_and(Option::is_none) && !w.pinned.contains(&k);
        if let Some(slot) = smooth.get_mut(k).filter(|_| one_order && free) {
            *slot = chain::runs_on(a, b).map_err(status)?;
        }
    }
    if smooth.contains(&true) {
        let at: Vec<f64> = w.lines.iter().map(|l| l.at).collect();
        let places =
            chain::vertex_places(&w.placed, &along, &smooth, (&at, ends)).map_err(status)?;
        (w.splits, w.cuts) = cut_at(&w.run, &places, &w.lines);
        w.smooth = smooth;
    }
    Ok(())
}

/// The fields of the edges of `w` whose neighbour allows no exact one ([`exact_field`]), sampled from
/// the face's exact partials, once the edges meet the side where they will.
fn sampled_fields(tie: &Tied<'_>, w: &mut SideWork, plain: bool) -> Result<()> {
    let Tied::Edges(tie) = tie else {
        return Ok(());
    };
    let lines: Vec<f64> = w.lines.iter().map(|l| l.at).collect();
    for (ew, ends) in w.edges.iter_mut().zip(w.splits.windows(2)) {
        let (None, Some(n), &[u0, u1]) = (&ew.field, &ew.neighbour, ends) else {
            continue;
        };
        cancelled()?;
        let face = tie.target.faces.get(n.face).ok_or(Error::Argument)?;
        let marks = sample_marks(ew, [u0, u1], &lines, plain)?;
        ew.field = Some(sampled_field(face, ew, n, ew.order, &marks)?);
    }
    Ok(())
}

/// Each edge's joints as they meet the side ([`EdgeWork::joints`]), its field read, at any order.
fn place_joints(w: &mut SideWork, plain: bool) -> Result<()> {
    let lines: Vec<f64> = w.lines.iter().map(|l| l.at).collect();
    for (ew, ends) in w.edges.iter_mut().zip(w.splits.windows(2)) {
        if let (Some(f), &[u0, u1]) = (&ew.field, ends) {
            ew.joints = joints_on_side(ew, f, [u0, u1], &lines, plain)?;
        }
    }
    Ok(())
}

/// Where the joints of the field `f` between the ends of `ew` meet the side, `ew`'s vertices at
/// `ends` ([`EdgeWork::joints`]): where the kernel places them (`chain::joint_places`), so that the
/// edge's speed along the side is continuous there. With them the knots of its curve where only the
/// speed jumps, which are joints at no order of the field.
fn joints_on_side(
    ew: &EdgeWork,
    f: &CrossField,
    ends: [f64; 2],
    lines: &[f64],
    plain: bool,
) -> Result<Vec<[f64; 2]>> {
    let [f0, f1] = ew.field_range;
    let jumps = joints(f, ew.order);
    let mut at: Vec<f64> = curve_knots(&f.e)
        .into_iter()
        .chain(jumps.iter().copied())
        .filter(|&s| f0 < s && s < f1)
        .collect();
    at.sort_by(f64::total_cmp);
    at.dedup();
    let along = if ew.field_with_side {
        [f0, f1]
    } else {
        at.reverse();
        [f1, f0]
    };
    let places = if plain {
        by_length(&at, along, ends, lines)
    } else {
        chain::joint_places(&f.e, &at, along, ends, lines).map_err(status)?
    };
    Ok(at
        .into_iter()
        .zip(places)
        .filter(|&(s, (_, turns))| turns || jumps.contains(&s))
        .map(|(s, (u, _))| [s, u])
        .collect())
}

/// Where the joints `at` of an edge meet a plain sheet's side, as the kernel's `chain::joint_places` gives it: by
/// the affine map of the field's range `along` onto the edge's side range `ends`, and from there on the line of
/// the grid each is one place with. A place moved onto its line is a joint, since the edge's speed changes there.
fn by_length(at: &[f64], along: [f64; 2], ends: [f64; 2], lines: &[f64]) -> Vec<(f64, bool)> {
    let mut places = vec![ends[0]];
    places.extend(at.iter().map(|&s| params::relabel(s, along, ends)));
    places.push(ends[1]);
    let settled = chain::settled(&places, lines);
    let inner = places.into_iter().zip(settled).skip(1).take(at.len());
    inner
        .map(|(from, to)| (to, !params::rounding(from, to, ends)))
        .collect()
}

/// An edge's pcurve as an iso line of its face's NURBS form.
struct IsoLine {
    /// The face's NURBS form.
    net: Net,
    /// The parameter constant on the line.
    across: Direction,
    /// Its value.
    value: f64,
    /// The line's interval of the other parameter.
    range: [f64; 2],
    /// Whether the other parameter increases along the edge's own direction.
    increasing: bool,
}

/// The face's NURBS form as a kernel net, when its (u, v) are a spline's.
fn nurbs_form(face: &Face) -> Result<Option<Net>> {
    let (u, v, net): (&Vec<f64>, &Vec<f64>, Vec<Vec<CPoint>>) = match face.parameters() {
        Surface::Spline {
            u_knots,
            v_knots,
            points,
        } => (
            u_knots,
            v_knots,
            points
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|&[x, y, z]| CPoint::new(x, y, z, NOW))
                        .collect()
                })
                .collect(),
        ),
        Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => (
            u_knots,
            v_knots,
            homogeneous
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|&[x, y, z, w]| CPoint::new(x, y, z, w))
                        .collect()
                })
                .collect(),
        ),
        _ => return Ok(None),
    };
    let rows = net.len();
    let cols = net.first().map_or(0, Vec::len);
    let p = u.len().checked_sub(rows + 1).ok_or(Error::Argument)?;
    let q = v.len().checked_sub(cols + 1).ok_or(Error::Argument)?;
    Net::new(net, p, q, u.clone(), v.clone())
        .map(Some)
        .map_err(status)
}

/// The edge's pcurve on `face` as an iso line of the face's NURBS form: a polynomial pcurve
/// whose control points all share u, or all share v, exactly.
fn iso_line(
    face: &Face,
    used: &Curve2,
    pcurve: &NurbsCurve,
    interval: [f64; 2],
) -> Result<Option<IsoLine>> {
    let Curve2::Spline { points, .. } = used else {
        return Ok(None);
    };
    let Some(&first) = points.first() else {
        return Ok(None);
    };
    let shares = |k: usize| {
        points
            .iter()
            .all(|p| p.get(k).is_some_and(|x| Some(x) == first.get(k)))
    };
    let [fu, fv] = first;
    let (across, value, along_u) = if shares(0) {
        (Direction::U, fu, false)
    } else if shares(1) {
        (Direction::V, fv, true)
    } else {
        return Ok(None);
    };
    let Some(net) = nurbs_form(face)? else {
        return Ok(None);
    };
    let [a, b] = interval;
    let at = |t: f64, span: Span| -> Result<f64> {
        let d = pcurve.derivs(t, span, 0).map_err(status)?;
        let p = d.first().ok_or(Error::Degenerate)?;
        Ok(if along_u { p.x } else { p.y })
    };
    let (ca, cb) = (at(a, Span::Left)?, at(b, Span::Right)?);
    if ca == cb {
        return Ok(None);
    }
    let increasing = cb > ca;
    Ok(Some(IsoLine {
        net,
        across,
        value,
        range: if increasing { [ca, cb] } else { [cb, ca] },
        increasing,
    }))
}

/// An edge's analytic neighbour.
#[derive(Clone, Copy)]
enum Analytic {
    /// A plane of this normal.
    Plane(Vec3),
    /// A cylinder's or a cone's rulings.
    Ruled(Ruling),
    /// A sphere of this centre.
    Sphere(Vec3),
    /// A revolution about the axis through the point.
    Revolution(Vec3, Vec3),
}

/// The plane matrix of a placed revolution with nothing baked in.
const IDENTITY: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// The analytic case of the edge `e` on `face` from the record, by its surface kind and the
/// kernel's exact on-surface and crossing predicates; `None` for anything else (sampled).
fn analytic_case(
    face: &Face,
    e: &NurbsCurve,
    cancel: Option<&CancelToken>,
) -> Result<Option<Analytic>> {
    let exact = || ExactSurface::new(&face.surface).map_err(record);
    let k = |v: solidcore_record::Vec3| Vec3::from(v);
    let crosses = |o: Vec3, z: Vec3| field::crosses_parallels(e, o, z, cancel).map_err(status);
    Ok(match &face.surface {
        Surface::Plane { .. } | Surface::PlaneThrough { .. } => {
            let s = exact()?;
            let Form::Plane { origin, du, dv } = s.form() else {
                return Ok(None);
            };
            let normal = field::plane_normal(k(du), k(dv));
            field::on_plane(e, k(origin), normal)
                .map_err(status)?
                .then_some(Analytic::Plane(normal))
        }
        Surface::Cylinder { .. } => {
            let s = exact()?;
            let Form::Cylinder { frame, radius } = s.form() else {
                return Ok(None);
            };
            let (o, z) = (k(frame.origin), k(frame.z));
            if !field::on_cylinder(e, o, z, radius).map_err(status)? {
                None
            } else if field::ruling_crosses(e, Ruling::Axis(z), cancel).map_err(status)? {
                Some(Analytic::Ruled(Ruling::Axis(z)))
            } else if crosses(o, z)? {
                Some(Analytic::Revolution(o, z))
            } else {
                None
            }
        }
        Surface::Cone { half_angle, .. } => {
            let s = exact()?;
            let Form::Cone {
                frame,
                radius_at_origin,
                slope,
            } = s.form()
            else {
                return Ok(None);
            };
            let (o, z) = (k(frame.origin), k(frame.z));
            let Some(apex) = field::cone_apex(o, z, radius_at_origin, slope) else {
                return Ok(None);
            };
            if !field::on_cone(e, apex, z, *half_angle).map_err(status)? {
                None
            } else if field::ruling_crosses(e, Ruling::Apex(apex), cancel).map_err(status)? {
                Some(Analytic::Ruled(Ruling::Apex(apex)))
            } else if crosses(o, z)? {
                Some(Analytic::Revolution(o, z))
            } else {
                None
            }
        }
        Surface::Sphere { .. } => {
            let s = exact()?;
            let Form::Sphere { frame, radius } = s.form() else {
                return Ok(None);
            };
            let o = k(frame.origin);
            field::on_sphere(e, o, radius)
                .map_err(status)?
                .then_some(Analytic::Sphere(o))
        }
        Surface::Torus { .. } => {
            let s = exact()?;
            let Form::Torus {
                frame,
                major,
                minor,
                ..
            } = s.form()
            else {
                return Ok(None);
            };
            let (o, z) = (k(frame.origin), k(frame.z));
            (field::on_torus(e, o, z, major, minor).map_err(status)? && crosses(o, z)?)
                .then_some(Analytic::Revolution(o, z))
        }
        Surface::PlacedRevolution {
            origin,
            axis,
            matrix,
            ..
        } if *matrix == IDENTITY => {
            let (o, z) = (Vec3::from(*origin), Vec3::from(*axis));
            crosses(o, z)?.then_some(Analytic::Revolution(o, z))
        }
        _ => None,
    })
}

/// Whether the face lies on one analytic surface, whose bend jumps nowhere (`CrossField::analytic`). A
/// general revolution does not count: its profile may be a spline whose bend jumps at a knot.
fn one_analytic_surface(face: &Face) -> bool {
    matches!(
        face.surface,
        Surface::Plane { .. }
            | Surface::PlaneThrough { .. }
            | Surface::Cylinder { .. }
            | Surface::Cone { .. }
            | Surface::Sphere { .. }
            | Surface::Torus { .. }
    )
}

/// The field of an analytic case along `e` with `+u` running `sense`.
fn analytic_field(a: Analytic, e: &NurbsCurve, sense: Sense, order: usize) -> Result<CrossField> {
    match a {
        Analytic::Plane(n) => field::plane(e, n, sense, order),
        Analytic::Ruled(r) => field::ruled(e, r, sense, order),
        Analytic::Sphere(c) => field::sphere(e, c, sense, order),
        Analytic::Revolution(p, axis) => field::revolution(e, p, axis, sense, order),
    }
    .map_err(status)
}

/// The edge's field on its neighbour where the neighbour allows an exact one (else `None`, and it is
/// sampled, [`sampled_fields`], along the edge's own curve), with its parameter range over the edge and
/// whether that parameter runs with the side. The case is decided from the record before anything is built;
/// `+u` points into the face, from the loop's orientation: for an iso line in the face's
/// parameters (the face lies left of its loop), else by the direction into the face across the
/// edge, which the natural field's `N_u` at the edge's middle either follows or opposes.
fn exact_field(
    face: &Face,
    ew: &EdgeWork,
    n: &Neighbour,
    order: usize,
    cancel: Option<&CancelToken>,
) -> Result<Option<(CrossField, [f64; 2], bool)>> {
    // an iso line of the face's NURBS form
    if let Some(iso) = iso_line(face, &n.record, &n.pcurve, ew.interval)? {
        // the other parameter increases along the loop where it increases along the edge and
        // the loop runs with the edge, or neither
        let increasing_on_loop = iso.increasing == n.forward;
        let sense = match (iso.across, increasing_on_loop) {
            // along +v the face lies at smaller u; along +u at larger v
            (Direction::U, true) | (Direction::V, false) => Sense::Reversed,
            _ => Sense::Natural,
        };
        let f = field::iso(
            &iso.net,
            iso.across,
            iso.value,
            iso.range,
            ew.tolerance,
            sense,
            order,
            cancel,
        )
        .map_err(status)?;
        let range = range_of_curve(&f.e);
        return Ok(Some((f, range, ew.with_side == iso.increasing)));
    }
    // the analytic cases
    if let Some(a) = analytic_case(face, &ew.curve, cancel)? {
        let probe = analytic_field(a, &ew.curve, Sense::Natural, 1)?;
        let nu = probe
            .n_u
            .as_ref()
            .ok_or(Error::Degenerate)?
            .eval_pt(ew.middle, Span::Left)
            .map_err(status)?;
        // the analytic `N^h_u` has weight 0: its first three coordinates are `w N_u`, `w > 0`
        let sense = if directions_aligned(Vec3::new(nu.x, nu.y, nu.z), n.into, 0.0, false) {
            Sense::Natural
        } else {
            Sense::Reversed
        };
        let made = CrossField {
            analytic: one_analytic_surface(face),
            ..analytic_field(a, &ew.curve, sense, order)?
        };
        return Ok(Some((made, range_of_curve(&ew.curve), ew.with_side)));
    }
    Ok(None)
}

/// A curve's parameter range.
fn range_of_curve(c: &NurbsCurve) -> [f64; 2] {
    let (a, b) = c.param_bounds();
    [a, b]
}

/// The field sampled at stations from the face's exact partials along the pcurve, `u` along
/// the direction into the face across the pcurve (F). The knots are even in the curve's
/// parameter and the stations at their Greville abscissae (`field::sample_sites`, where the
/// interpolation is well posed); a converted conic's pcurve is read at the record's angle there,
/// with its derivatives (`chain::conic_angle`), so each station's derivatives are along the
/// curve's own parameter.
///
/// **As many stations as the face needs.** The field is exact only at its stations; between them
/// its `N_u` is the interpolant's, and the seam's normals there differ by about the angle between
/// it and the face's own `N_u` (the strip's cross derivative is `−α N_u + β E'`, `E'` exact). So
/// the field is checked where a cubic interpolant strays most, the middle between two stations,
/// against a station computed there: where some `N_u` lies farther than the kernel's angle floor
/// (`ANG_TOL_DEG`) from the face's, every span is halved and the field sampled again, up to
/// `SAMPLED_HALVINGS` times (the interpolation error falls as the fourth power of the span, so
/// each halving divides it by about 16). A field still past the floor then is used as it is: the
/// seam measures and reports what holds, as for any sampled field. The first sampling is
/// `SAMPLED_STATIONS`' (a 50 mm side of a pocket needs no more); a window's whole closed rim on a
/// cylinder, one edge 191 mm round, strayed 1.4° there and 0.05° after one halving.
fn sampled_field(
    face: &Face,
    ew: &EdgeWork,
    n: &Neighbour,
    order: usize,
    marks: &[f64],
) -> Result<CrossField> {
    let exact = ExactSurface::new(face.parameters()).map_err(record)?;
    let [a, b] = range_of_curve(&ew.curve);
    let station_at = |s: f64| -> Result<field::Station> {
        let [t, dt, ddt] = if ew.conic {
            chain::conic_angle(&ew.curve, s).map_err(status)?
        } else {
            // the pcurve ends where the record's edge does, within the tolerance of the curve's
            [s.clamp(ew.interval[0], ew.interval[1]), 1.0, 0.0]
        };
        let span = if t >= b { Span::Right } else { Span::Left };
        let d = n.pcurve.derivs(t, span, 2).map_err(status)?;
        let (Some(p), Some(c1), Some(c2)) = (d.first(), d.get(1), d.get(2)) else {
            return Err(Error::Degenerate);
        };
        let (_, su, sv) = exact.derivs(p.x, p.y).ok_or(Error::Degenerate)?;
        let (suu, suv, svv) = exact.second(p.x, p.y).ok_or(Error::Degenerate)?;
        Ok(field::station(
            s,
            [su, sv, suu, suv, svv].map(Vec3::from),
            [c1.x, c1.y],
            [c2.x, c2.y],
            [dt, ddt],
            n.forward,
        ))
    };
    let mut spans = SAMPLED_STATIONS - SAMPLED_DEGREE;
    for halving in 0..=SAMPLED_HALVINGS {
        cancelled()?;
        let knots = params::clamped_uniform(a, b, spans + SAMPLED_DEGREE, SAMPLED_DEGREE);
        // the sites' knots may lie anywhere, so each beside a mark is on it
        let knots = settled_knots(knots, SAMPLED_DEGREE, marks);
        let sites = field::sample_sites(&knots, SAMPLED_DEGREE).map_err(status)?;
        let stations = sites
            .iter()
            .map(|&s| station_at(s))
            .collect::<Result<Vec<_>>>()?;
        let mut made =
            field::sampled(&ew.curve, &stations, &knots, SAMPLED_DEGREE, order).map_err(status)?;
        made.analytic = one_analytic_surface(face);
        if halving == SAMPLED_HALVINGS || within_floor(&made, &sites, &station_at)? {
            return Ok(made);
        }
        spans *= 2;
    }
    Err(Error::Internal(format!(
        "{OP}: a sampled field past its last halving"
    )))
}

/// The places on an edge's curve, its ends first and last, that a knot of a field sampled along it
/// is one with where it lies beside one (module notes, Places that are one): the curve's own knots,
/// and where the lines `lines` of the side's grid cross the edge, whose vertices are at `ends`.
fn sample_marks(ew: &EdgeWork, ends: [f64; 2], lines: &[f64], plain: bool) -> Result<Vec<f64>> {
    let [a, b] = range_of_curve(&ew.curve);
    let bare = CrossField {
        kind: FieldKind::None,
        e: ew.curve.clone(),
        n_u: None,
        n_uu: None,
        n_us: None,
        analytic: false,
    };
    // the edge as it will meet the side
    let joints = joints_on_side(ew, &bare, ends, lines, plain)?;
    let mut own = vec![a];
    own.extend(curve_knots(&ew.curve));
    own.push(b);
    let mut crossings: Vec<f64> = lines
        .iter()
        .filter(|&&u| ends[0] < u && u < ends[1])
        .map(|&u| param_through(&joints, ew, ends, u))
        .collect();
    crossings.sort_by(f64::total_cmp);
    crossings.insert(0, a);
    crossings.push(b);
    let mut marks = chain::settled(&crossings, &own);
    marks.extend(own);
    marks.sort_by(f64::total_cmp);
    marks.dedup();
    Ok(marks)
}

/// The clamped knots `knots` of degree `degree` with the inner ones on the marks they lie beside
/// (`chain::settled`).
fn settled_knots(mut knots: Vec<f64>, degree: usize, marks: &[f64]) -> Vec<f64> {
    let end = knots.len().saturating_sub(degree);
    if let Some(span) = knots.get_mut(degree..end) {
        let settled = chain::settled(span, marks);
        span.copy_from_slice(&settled);
    }
    knots
}

/// Whether `made`'s `N_u` lies within the kernel's angle floor of the face's own (`station_at`)
/// at the middle between every two of its stations `sites` ([`sampled_field`]); a field with no
/// `N_u` (G0) is.
fn within_floor(
    made: &CrossField,
    sites: &[f64],
    station_at: &dyn Fn(f64) -> Result<field::Station>,
) -> Result<bool> {
    let Some(nu) = made.n_u.as_ref() else {
        return Ok(true);
    };
    for pair in sites.windows(2) {
        let [x0, x1] = [pair.first(), pair.get(1)].map(|x| x.copied().unwrap_or(f64::NAN));
        let m = params::mid(x0, x1);
        // `N^h_u = (w N_u, 0)`, `w > 0`: its first three coordinates point along `N_u`
        let h = nu.eval_pt(m, Span::Left).map_err(status)?;
        let face = station_at(m)?.n_u;
        let angle = angle_between_deg(Vec3::new(h.x, h.y, h.z), face);
        if angle.is_nan() || angle > ANG_TOL_DEG {
            return Ok(false);
        }
    }
    Ok(true)
}

// ---- step 4: the targets ------------------------------------------------------------------

/// The edge (index in the side's order) whose side range holds `[lo, hi]`.
fn edge_holding(w: &SideWork, lo: f64, hi: f64) -> Result<usize> {
    w.splits
        .windows(2)
        .position(|s| matches!(s, [a, b] if *a <= lo && hi <= *b))
        .ok_or_else(|| Error::Internal(format!("{OP}: a piece of the side outside its edges")))
}

/// The field's parameter at the side's parameter `u` on edge `ew`, whose side range is `range`:
/// through the edge's ends and its field's joints, affine between them (module notes, Places that
/// are one).
fn field_param(ew: &EdgeWork, ends: [f64; 2], u: f64) -> f64 {
    param_through(&ew.joints, ew, ends, u)
}

/// [`field_param`] with the edge's joints given, before they are kept on it.
fn param_through(joints: &[[f64; 2]], ew: &EdgeWork, [u0, u1]: [f64; 2], u: f64) -> f64 {
    let [f0, f1] = ew.field_range;
    let (from, to) = if ew.field_with_side {
        (f0, f1)
    } else {
        (f1, f0)
    };
    let mut before = [from, u0];
    for &next in joints.iter().chain(std::iter::once(&[to, u1])) {
        if u <= next[1] {
            let f = params::fraction(u, before[1], next[1]);
            return params::lerp(before[0], next[0], f);
        }
        before = next;
    }
    to
}

/// The first knot span across the sheet at each part of a run, from the side inwards.
fn first_spans(ts: &TSpline, run: &SheetRun) -> Result<Vec<[f64; 2]>> {
    let mut spans = Vec::new();
    for p in &run.parts {
        let [[s0, s1], [t0, t1]] = ts.chart_domain(p.chart).ok_or(Error::Argument)?;
        let from = match p.side {
            Side::T0 => t0,
            Side::T1 => t1,
            Side::S0 => s0,
            Side::S1 => s1,
        };
        let to = ts.first_span(p.chart, p.side).map_err(|e| cage(&e))?;
        spans.push([from, to]);
    }
    Ok(spans)
}

/// Step 4 for one side: its plan over its pieces (`side_plan`), its corners named where the
/// adjacent side is attached too.
fn plan_of(
    ts: &TSpline,
    work: &[SideWork],
    i: usize,
    (told, way): (Told, Way),
    cancel: Option<&CancelToken>,
) -> Result<(SidePlan, [usize; 2])> {
    let w = work.get(i).ok_or(Error::Argument)?;
    let lines = ts.run_lines(&w.run);
    let grid: Vec<f64> = w.lines.iter().map(|l| l.at).collect();
    let mut pieces = Vec::new();
    let mut orders = Vec::new();
    for pair in w.breaks.windows(2) {
        let [lo, hi] = [pair.first(), pair.get(1)].map(|x| x.copied().unwrap_or(f64::NAN));
        let k = edge_holding(w, lo, hi)?;
        let (Some(ew), Some(&u0), Some(&u1)) =
            (w.edges.get(k), w.splits.get(k), w.splits.get(k + 1))
        else {
            return Err(Error::Argument);
        };
        orders.push(ew.order);
        let field = ew.field.as_ref().ok_or(Error::Degenerate)?;
        let (a, b) = (field_param(ew, [u0, u1], lo), field_param(ew, [u0, u1], hi));
        // each end the knot of the field's curve it is one point with (module notes, Places that
        // are one); the two pieces at a break read it alike
        let onto =
            |x: f64| chain::onto_knot(&field.e, x, ew.tolerance).map_err(|e| side_error(w, e));
        let (a, b) = match (onto(a)?, onto(b)?) {
            (c, d) if c != d && (c < d) == (a < b) => (c, d),
            _ => (a, b),
        };
        pieces.push(TargetPiece {
            field,
            range: if ew.field_with_side { [a, b] } else { [b, a] },
            reversed: !ew.field_with_side,
            side_range: [lo, hi],
            joints: &ew.joints,
        });
    }
    let mut vertices = Vec::new();
    let last = w.breaks.len().saturating_sub(1);
    for (b, &u) in w.breaks.iter().enumerate() {
        // the free row of the higher of the two pieces at the break (the side's order on a side
        // of one order); a closed run's anchor is between its last piece and its first
        let around = if w.run.closed && (b == 0 || b == last) {
            [orders.first(), orders.last()]
        } else {
            [b.checked_sub(1).and_then(|i| orders.get(i)), orders.get(b)]
        };
        let at = around
            .into_iter()
            .flatten()
            .copied()
            .max()
            .unwrap_or(w.order);
        let d_free = if at == 0 {
            Vec3::ZERO
        } else {
            Vec3::from(
                ts.free_direction_on(w.run.chart, w.side, free_order(w.band, at), u)
                    .map_err(|e| cage(&e))?,
            )
        };
        let fade = params::span_at(&lines, u).ok_or(Error::Degenerate)?;
        // a kink of the loop, at one of the chain's vertices (the breaks hold their values)
        let bisect = w
            .splits
            .iter()
            .zip(&w.bisect)
            .find_map(|(&x, &b)| if x == u { b } else { None });
        vertices.push(Vertex {
            d_free,
            fade,
            bisect,
        });
    }
    let input = SideInput {
        pieces: &pieces,
        order: w.order,
        vertices: &vertices,
        corners: [
            corner_at(work, i, 0).is_some(),
            corner_at(work, i, 1).is_some(),
        ],
        lines: &grid,
    };
    let planned = match (w.run.closed, mixed(w)) {
        (true, false) => closed_side_plan(&input, cancel),
        (false, false) => side_plan(&input, cancel),
        (true, true) => closed_side_plan_orders(&input, &orders, cancel),
        (false, true) => side_plan_orders(&input, &orders, cancel),
    };
    let mut plan = planned.map_err(|e| side_error(w, e))?;
    plan.set_depth(&first_spans(ts, &w.run)?);
    if w.order == 0 {
        return Ok((plan, [0, 0]));
    }
    // the order whose free row lies at a place of the side: that of the piece there
    let order_at = |u: f64| {
        let at = orders
            .iter()
            .zip(w.breaks.windows(2))
            .filter(|(_, b)| matches!(b, [lo, hi] if *lo <= u && u <= *hi))
            .map(|(&o, _)| o)
            .max()
            .unwrap_or(w.order);
        free_order(w.band, at.max(1))
    };
    let back = if told == Told::Attach {
        // what cannot be read there tells nothing, and never refuses a sheet that builds
        plan.turned_back(&grid, &mut |u| {
            ts.free_point_on(w.run.chart, w.side, order_at(u), u)
                .ok()
                .map(Vec3::from)
        })
        .unwrap_or([0, 0])
    } else {
        [0, 0]
    };
    // the free row all along the side, at the lines of the grid the side is planned on (module
    // notes, Thin bands); the cage's own refusal is kept past the kernel's call
    let mut refusal: Option<Error> = None;
    let mut row = |u: f64, order: usize| {
        let order = if way == Way::Plain {
            order_at(u)
        } else {
            free_order(w.band, order.max(1))
        };
        ts.free_direction_on(w.run.chart, w.side, order, u)
            .map(Vec3::from)
            .map_err(|e| {
                refusal = Some(cage(&e));
                SolidError::invalid_input(OP, "no free row at a place of the side")
            })
    };
    if told != Told::Attach {
        plan.keep_lengths();
    }
    match way {
        Way::Plain => plan.stay_plain(),
        Way::Square => plan.stand_square(),
        Way::Leaning => {}
    }
    let followed = plan.follow(&lines, &mut row);
    if let Some(e) = refusal {
        return Err(e);
    }
    followed.map_err(|e| side_error(w, e))?;
    Ok((plan, back))
}

/// Step 4's corners: each sheet corner of two attached sides solved from the plan of the side
/// whose part there is the chart's T side (`a`) and the other's (`b`), each at its run's start or
/// end. Per side, its start's and end's values.
fn solve_corners(
    work: &[SideWork],
    plans: &[SidePlan],
    cancel: Option<&CancelToken>,
) -> Result<Vec<[Option<CornerEnd>; 2]>> {
    let mut out: Vec<[Option<CornerEnd>; 2]> = work.iter().map(|_| [None, None]).collect();
    for (ia, wa) in work.iter().enumerate() {
        for a_end in [false, true] {
            let end = usize::from(a_end);
            if !end_part(&wa.run, end).is_some_and(|p| matches!(p.side, Side::T0 | Side::T1)) {
                continue;
            }
            let Some((ib, f)) = corner_at(work, ia, end) else {
                continue;
            };
            cancelled()?;
            let b_end = f == 1;
            let (Some(pa), Some(pb)) = (plans.get(ia), plans.get(ib)) else {
                return Err(Error::Argument);
            };
            let [ca, cb] = corner_solve(
                CornerSide {
                    plan: pa,
                    at_end: a_end,
                },
                CornerSide {
                    plan: pb,
                    at_end: b_end,
                },
                cancel,
            )
            .map_err(|e| side_error(wa, e))?;
            if let Some(slot) = out.get_mut(ia).and_then(|e| e.get_mut(end)) {
                *slot = Some(ca);
            }
            if let Some(slot) = out.get_mut(ib).and_then(|e| e.get_mut(f)) {
                *slot = Some(cb);
            }
        }
    }
    Ok(out)
}

/// Step 5 for one side: the targets' jets at the run's stations, each read at the place of its edge
/// the kernel gives it (`spacing::cage_places`), across in the cross parameter of the side of its
/// name.
fn jets_of(
    ts: &TSpline,
    w: &SideWork,
    targets: &[PieceTargets],
    at_joints: bool,
) -> Result<Vec<[[f64; 3]; 3]>> {
    let mut out = Vec::new();
    let stations = ts
        .side_stations_on(w.run.chart, w.side)
        .map_err(|e| cage(&e))?;
    let [lo, hi] = w.run.range();
    // a fill's and a replacement's cage is laid out by arc length (module notes, Smooth vertices)
    let places = if at_joints {
        places_of(ts, w, targets, stations)?
    } else {
        stations
    };
    for u in places {
        // the first piece holding the station, or a later one of a higher order (at an order
        // change the higher piece's jet, as the cage's fit reads the station; module notes); a
        // closed run's anchor is held by its first piece and, one period on, by its last
        let mut best: Option<(&PieceTargets, f64)> = None;
        for t in targets {
            let at = if t.range[0] <= u && u <= t.range[1] {
                u
            } else if w.run.closed && u == lo && t.range[1] == hi {
                hi
            } else {
                continue;
            };
            if best.is_none_or(|(b, _)| piece_order(t) > piece_order(b)) {
                best = Some((t, at));
            }
        }
        let (piece, at) = best.ok_or(Error::Degenerate)?;
        // a piece's range and its rows' may differ by rounding
        let [a, b] = piece.rows.first().map_or(piece.range, range_of_curve);
        let at = if at_joints { at.max(a).min(b) } else { at };
        out.push(jet_across(&piece.rows, at, w.side.is_high()).map_err(status)?);
    }
    Ok(out)
}

/// The places of the side's edges the cage `ts` takes for `stations`: edge by edge, the edges that run
/// on into one another through a smooth vertex as one, which they are to the sheet.
fn places_of(
    ts: &TSpline,
    w: &SideWork,
    targets: &[PieceTargets],
    mut stations: Vec<f64>,
) -> Result<Vec<f64>> {
    let lines = ts.run_lines(&w.run);
    let [s_degree, t_degree] = ts.degree();
    let degree = if matches!(w.side, Side::S0 | Side::S1) {
        t_degree
    } else {
        s_degree
    };
    let ends: Vec<f64> = w
        .splits
        .iter()
        .zip(&w.smooth)
        .filter_map(|(&u, &smooth)| (!smooth).then_some(u))
        .collect();
    for ends in ends.windows(2) {
        let &[u0, u1] = ends else { continue };
        let pieces: Vec<&NurbsCurve> = targets
            .iter()
            .filter(|t| u0 <= t.range[0] && t.range[1] <= u1)
            .filter_map(|t| t.rows.first())
            .collect();
        stations = cage_places(&pieces, &lines, degree, &stations).map_err(status)?;
    }
    Ok(stations)
}

// ---- step 6: the faces ----------------------------------------------------------------------

/// How a face is turned: u and v swapped first, then each negated (exactly: the net reversed
/// and the knots negated).
#[derive(Clone, Copy)]
struct Frame {
    swap: bool,
    neg_u: bool,
    neg_v: bool,
}

/// The frame of a side's strips: `u` along the side, the side at `v = v_min`.
fn strip_frame(side: Side) -> Frame {
    Frame {
        swap: matches!(side, Side::S0 | Side::S1),
        neg_u: false,
        neg_v: side.is_high(),
    }
}

/// The frame of the corner `[S side, T side]`: the T side's rows at `v = v_min`, the S side's
/// columns at `u = u_min`.
fn corner_frame([s, t]: [Side; 2]) -> Frame {
    Frame {
        swap: false,
        neg_u: s.is_high(),
        neg_v: t.is_high(),
    }
}

/// `s` with its parameter `dir` negated: the same surface.
fn negated(s: &Net, dir: Direction) -> Result<Net> {
    let (p, q) = s.degrees();
    let mut net = s.cpts();
    let (mut u, mut v) = (s.u_knots().to_vec(), s.v_knots().to_vec());
    match dir {
        Direction::U => {
            net.reverse();
            u = params::turned_round(&u);
        }
        Direction::V => {
            for row in &mut net {
                row.reverse();
            }
            v = params::turned_round(&v);
        }
        Direction::UV => return Err(Error::Argument),
    }
    Net::new(net, p, q, u, v).map_err(status)
}

/// `s`, in the sheet's (s, t), turned into `frame`.
fn to_frame(s: &Net, frame: Frame) -> Result<Net> {
    let mut out = s.clone();
    if frame.swap {
        out.swap_uv();
    }
    if frame.neg_u {
        out = negated(&out, Direction::U)?;
    }
    if frame.neg_v {
        out = negated(&out, Direction::V)?;
    }
    Ok(out)
}

/// `s`, in `frame`, turned back into the sheet's (s, t).
fn from_frame(s: &Net, frame: Frame) -> Result<Net> {
    let mut out = s.clone();
    if frame.neg_v {
        out = negated(&out, Direction::V)?;
    }
    if frame.neg_u {
        out = negated(&out, Direction::U)?;
    }
    if frame.swap {
        out.swap_uv();
    }
    Ok(out)
}

/// Where a face along a side lies.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    /// In the corner at the side's start.
    CornerLow,
    /// In a strip.
    Strip,
    /// In the corner at the side's end.
    CornerHigh,
}

/// One side's faces made exact, each in its chart's `(s, t)`, with its chart and rectangle there,
/// its interval of the run's parameter (its target piece's), its part of the run and its slot,
/// in the run's order.
struct SideFaces {
    faces: Vec<Net>,
    rects: Vec<(usize, [[f64; 2]; 2])>,
    ranges: Vec<[f64; 2]>,
    parts: Vec<usize>,
    slots: Vec<Slot>,
    /// At the run's joins, the largest difference of the two strips' columns before they were
    /// made one ([`SideSeam::join_mismatch`]).
    join_mismatch: f64,
    /// Per face, the factor `exact_side` multiplied it by along the run (its edge's weight, on the
    /// edge's own degree; `None`: not multiplied) and the face's interval of the run's parameter
    /// that factor lies on: a corner face's version carries it ([`version_scale`]).
    scales: Vec<(Option<CurveFunction>, [f64; 2])>,
    /// Per face, its piece's order (module notes, Per-edge orders).
    orders: Vec<usize>,
    /// The eases at the side's order changes, each its interval of the run's parameter.
    eases: Vec<[f64; 2]>,
}

/// The pieces of chart `chart`'s corner `name`, none where it is not a corner of two attached
/// sides.
fn corner_pieces(px: &[ChartPieces], chart: usize, name: [Side; 2]) -> &[CagePiece] {
    px.iter()
        .find(|p| p.chart == chart)
        .and_then(|p| p.corners.iter().find(|(c, _)| *c == name))
        .map(|(_, list)| list.as_slice())
        .unwrap_or_default()
}

/// The strip pieces of chart `chart`'s attached side `side`, in the chart's own order.
fn strip_pieces(px: &[ChartPieces], chart: usize, side: Side) -> &[CagePiece] {
    px.iter()
        .find(|p| p.chart == chart)
        .and_then(|p| p.strips.iter().find(|(s, _)| *s == side))
        .map(|(_, list)| list.as_slice())
        .unwrap_or_default()
}

/// `face` with its knots across, one span between the values `from`, relabelled to the span `to`
/// (each knot mapped affinely, the span's ends exactly): an affine change of parameter, so the
/// same surface (module notes). Nothing changes when the spans are the same.
fn relabel_v(face: &mut Net, from: [f64; 2], to: [f64; 2]) {
    if from == to {
        return;
    }
    let [a, b] = from;
    let [c, d] = to;
    for k in face.v_knots_mut() {
        *k = params::relabel(*k, [a, b], [c, d]);
    }
}

/// A net's first and last knot across.
fn v_span(face: &Net) -> [f64; 2] {
    let v = face.v_knots();
    [
        v.first().copied().unwrap_or(f64::NAN),
        v.last().copied().unwrap_or(f64::NAN),
    ]
}

/// Step 6 for one side: its strips (chart by chart along its run) and its corner faces, each
/// corner face split only at this side's own vertices and as deep as the strip, turned into the
/// run's frame and made exact together (`exact_side`), then turned back (module notes).
fn exact_faces(
    fitted: &TSpline,
    saved: &TSpline,
    sides: &[(usize, Side, usize)],
    w: &SideWork,
    targets: &[PieceTargets],
    cancel: Option<&CancelToken>,
) -> Result<SideFaces> {
    let px = fitted
        .attached_pieces_on(sides, &w.cuts)
        .map_err(|e| cage(&e))?;
    // A run meeting itself has its corner face at both ends: each end's version is split only at
    // that end's own vertices, as a corner's two sides' versions are (the other end's part's cuts
    // left out).
    let at_corner = |end: usize| -> Result<Option<Vec<ChartPieces>>> {
        if !w.run.meets_itself() {
            return Ok(None);
        }
        let other = end_part(&w.run, usize::from(end == 0)).map(|p| (p.chart, p.side));
        let cuts: PartCuts = w
            .cuts
            .iter()
            .filter(|(k, _)| Some(*k) != other)
            .cloned()
            .collect();
        fitted
            .attached_pieces_on(sides, &cuts)
            .map(Some)
            .map_err(|e| cage(&e))
    };
    let (low, high) = (at_corner(0)?, at_corner(1)?);
    // each piece's slot and part, in the run's order
    let in_run = |pieces: &[CagePiece], reversed: bool| -> Vec<CagePiece> {
        let mut v = pieces.to_vec();
        if reversed {
            v.reverse();
        }
        v
    };
    let last = w.run.parts.len().saturating_sub(1);
    let mut list: Vec<(Slot, usize, CagePiece)> = Vec::new();
    if let (Some((c, name)), Some(p)) = (corner_name(&w.run, 0), w.run.parts.first()) {
        for piece in in_run(
            corner_pieces(low.as_deref().unwrap_or(&px), c, name),
            p.reversed,
        ) {
            list.push((Slot::CornerLow, 0, piece));
        }
    }
    for (k, part) in w.run.parts.iter().enumerate() {
        for piece in in_run(strip_pieces(&px, part.chart, part.side), part.reversed) {
            list.push((Slot::Strip, k, piece));
        }
    }
    if let (Some((c, name)), Some(p)) = (corner_name(&w.run, 1), w.run.parts.last()) {
        for piece in in_run(
            corner_pieces(high.as_deref().unwrap_or(&px), c, name),
            p.reversed,
        ) {
            list.push((Slot::CornerHigh, last, piece));
        }
    }
    if list.len() != targets.len() {
        return Err(Error::Internal(format!(
            "{OP}: {} faces along side {:?} for {} target pieces",
            list.len(),
            w.side,
            targets.len()
        )));
    }
    // in the run's frame: `u` along the run, `v` across from the side on the first face's knots
    let mut faces = Vec::new();
    let mut spans = Vec::new();
    let mut pieces = Vec::new();
    let mut common: Option<[f64; 2]> = None;
    for ((_, k, p), t) in list.iter().zip(targets) {
        let part = w.run.parts.get(*k).ok_or(Error::Argument)?;
        let mut face = to_frame(
            &surface_from_tensor(&p.surface).map_err(status)?,
            strip_frame(part.side),
        )?;
        if part.reversed {
            face = negated(&face, Direction::U)?;
        }
        let own = v_span(&face);
        let to = *common.get_or_insert(own);
        relabel_v(&mut face, own, to);
        spans.push((own, to));
        let r = face.parameter_bounds();
        let named = (part.chart, part.side) == (w.run.chart, w.run.side);
        if named && (r.ul != t.range[0] || r.ur != t.range[1]) {
            return Err(Error::Internal(format!(
                "{OP}: a face along side {:?} is not its piece's range",
                w.side
            )));
        }
        pieces.push(PieceTargets {
            range: [r.ul, r.ur],
            rows: t.rows.clone(),
            kind: t.kind,
        });
        faces.push(face);
    }
    // each face at its piece's order; where two differ, the higher eases to the lower over about
    // one cage span, ending on a cage line (module notes, Per-edge orders)
    let orders: Vec<usize> = targets.iter().map(piece_order).collect();
    let mut drops = Vec::new();
    let mut eases = Vec::new();
    let mut wrap_drop = false;
    if mixed(w) {
        // the saved cage's lines: an ease runs over about one of its spans whatever the band
        let lines = saved.run_lines(&w.run);
        let last = targets.len().saturating_sub(1);
        let mut pairs: Vec<(usize, usize, f64)> =
            (1..targets.len()).map(|n| (n - 1, n, 1.0)).collect();
        if let Some(k) = w.wrap.filter(|_| last > 0) {
            pairs.push((last, 0, params::inverse(k)));
        }
        for (before, after, scale) in pairs {
            let (Some(&kb), Some(&ka)) = (orders.get(before), orders.get(after)) else {
                return Err(Error::Internal(format!("{OP}: a face without its order")));
            };
            if kb == ka {
                continue;
            }
            let (higher, at_end) = if kb > ka {
                (before, true)
            } else {
                (after, false)
            };
            let (ease_end, span) = ease_end(&faces, targets, &orders, &lines, higher, at_end)?;
            drops.push(OrderDrop {
                before,
                after,
                scale,
                ease_end,
            });
            eases.push(span);
            wrap_drop |= after == 0 && before == last;
        }
    }
    let made = if mixed(w) {
        exact_side_orders(&faces, &pieces, &orders, &drops, cancel)
    } else {
        exact_side(&faces, &pieces, w.order, cancel)
    }
    .map_err(|e| side_error(w, e))?;
    let scales: Vec<(Option<CurveFunction>, [f64; 2])> = made
        .scales
        .into_iter()
        .zip(pieces.iter().map(|p| p.range))
        .collect();
    let mut faces = made.faces;
    // a join's column once, its two versions' difference measured (module notes); an order
    // change's copy measured the same way
    let mut join_mismatch = made.drop_mismatch;
    for n in 1..faces.len() {
        let joins = matches!((list.get(n - 1), list.get(n)), (Some(a), Some(b)) if a.1 != b.1);
        if !joins {
            continue;
        }
        let (before, after) = faces.split_at_mut(n);
        if let (Some(a), Some(b)) = (before.last(), after.first_mut()) {
            join_mismatch = join_mismatch.max(share_column(a, b).map_err(|e| side_error(w, e))?);
        }
    }
    // a closed run's wrap pair at its anchor: the last face's column, by K, is the first's (made
    // so already where the order changes there)
    if let (Some(k), false) = (w.wrap, wrap_drop) {
        let Some((end, head)) = faces.split_last_mut() else {
            return Err(Error::Internal(format!("{OP}: a closed side with no face")));
        };
        let measured = if let Some(first) = head.first_mut() {
            share_column_scaled(end, first, k)
        } else {
            let before = end.clone();
            share_column_scaled(&before, end, k)
        };
        join_mismatch = join_mismatch.max(measured.map_err(|e| side_error(w, e))?);
    }
    // back into each chart's (s, t)
    let mut out = Vec::with_capacity(faces.len());
    for ((face, (_, k, _)), &(own, to)) in faces.into_iter().zip(&list).zip(&spans) {
        let part = w.run.parts.get(*k).ok_or(Error::Argument)?;
        let mut f = face;
        relabel_v(&mut f, to, own);
        if part.reversed {
            f = negated(&f, Direction::U)?;
        }
        out.push(from_frame(&f, strip_frame(part.side))?);
    }
    Ok(SideFaces {
        faces: out,
        rects: list
            .iter()
            .map(|(_, k, p)| {
                let chart = w.run.parts.get(*k).map_or(0, |q| q.chart);
                (chart, p.rect)
            })
            .collect(),
        ranges: targets.iter().map(|t| t.range).collect(),
        parts: list.iter().map(|(_, k, _)| *k).collect(),
        slots: list.iter().map(|(s, _, _)| *s).collect(),
        join_mismatch,
        scales,
        orders,
        eases,
    })
}

/// Where an ease at an order change ends (module notes, Per-edge orders): from the vertex at the
/// higher face's start (or its end, `at_end`) away into it, through faces of its order and never
/// past the side's first or last face, on the cage line nearest one cage span from the vertex (the
/// span on the higher face's side, which a vertex on a line starts), or on the walk's last face's
/// far end where it is nearer or no line lies beyond. Each face's knots inside it are cage lines,
/// so the ease adds no knot value. The end as the face and its knot in the face's own `u`
/// ([`OrderDrop::ease_end`]), and the ease's interval of the run's parameter.
fn ease_end(
    faces: &[Net],
    targets: &[PieceTargets],
    orders: &[usize],
    lines: &[f64],
    higher: usize,
    at_end: bool,
) -> Result<((usize, f64), [f64; 2])> {
    let lost = || Error::Internal(format!("{OP}: an order change without its faces"));
    let kh = orders.get(higher).copied().ok_or_else(lost)?;
    let first = targets.get(higher).ok_or_else(lost)?;
    let v = if at_end {
        first.range[1]
    } else {
        first.range[0]
    };
    // the cage span on the higher face's side, and the point one span from the vertex
    let aim = if at_end {
        let from = lines.iter().copied().filter(|&x| x >= v).reduce(f64::min);
        let to = lines.iter().copied().filter(|&x| x < v).reduce(f64::max);
        from.zip(to).map(|(a, b)| params::one_span(v, a, b))
    } else {
        let from = lines.iter().copied().filter(|&x| x <= v).reduce(f64::max);
        let to = lines.iter().copied().filter(|&x| x > v).reduce(f64::min);
        from.zip(to).map(|(a, b)| params::one_span(v, a, b))
    };
    // the candidates along the walk: (face, knot in its u, place in the run's parameter)
    let mut best: Option<((usize, f64), f64, f64)> = None;
    let mut g = higher;
    loop {
        let (Some(face), Some(t)) = (faces.get(g), targets.get(g)) else {
            return Err(lost());
        };
        let r = face.parameter_bounds();
        let next = if at_end {
            g.checked_sub(1)
        } else {
            Some(g + 1)
        };
        let walk_on = next.is_some_and(|n| orders.get(n) == Some(&kh));
        let far = if at_end { r.ul } else { r.ur };
        let far_run = if at_end { t.range[0] } else { t.range[1] };
        let mut knots: Vec<f64> = face
            .u_knots()
            .iter()
            .copied()
            .filter(|&x| r.ul < x && x < r.ur)
            .collect();
        knots.dedup();
        if at_end {
            knots.reverse();
        }
        let mut list: Vec<(f64, f64)> = knots
            .into_iter()
            .map(|x| (x, params::relabel(x, [r.ul, r.ur], t.range)))
            .collect();
        if !walk_on || lines.contains(&far_run) {
            list.push((far, far_run));
        }
        for (x, place) in list {
            let off = aim.map_or(0.0, |a| params::gap(place, a));
            if aim.is_none() || best.is_none_or(|(_, _, d)| off < d) {
                best = Some(((g, x), place, off));
            }
        }
        match next {
            Some(n) if walk_on => g = n,
            _ => break,
        }
    }
    let (end, place, _) = best.ok_or_else(lost)?;
    let span = if at_end { [place, v] } else { [v, place] };
    Ok((end, span))
}

/// The faces joined in order along `dir` (each one's end meets the next one's start), in
/// reverse order when `reverse`.
fn joined(mut list: Vec<Net>, dir: Direction, reverse: bool) -> Result<Net> {
    if reverse {
        list.reverse();
    }
    let mut it = list.into_iter();
    let mut acc = it.next().ok_or(Error::Degenerate)?;
    for next in it {
        acc = join(&acc, &next, dir, 0.0).map_err(status)?;
    }
    Ok(acc)
}

/// Whether the rectangle `rect` touches `side` of the domain `[ds, dt]`.
fn touches(rect: [[f64; 2]; 2], side: Side, [ds, dt]: [[f64; 2]; 2]) -> bool {
    let [[s0, s1], [t0, t1]] = rect;
    match side {
        Side::S0 => s0 == ds[0],
        Side::S1 => s1 == ds[1],
        Side::T0 => t0 == dt[0],
        Side::T1 => t1 == dt[1],
    }
}

/// A face along an attached side: its index among the faces, its part of the side's run (an
/// index into its parts) and its interval of the run's parameter.
type Along = (usize, usize, [f64; 2]);

/// The interval of the run's parameter of the face of `m` in `slot` whose rectangle (in its chart)
/// has the same range along `side` as `rect`, with its part.
fn range_of(
    m: &SideFaces,
    slot: Slot,
    rect: [[f64; 2]; 2],
    side: Side,
) -> Option<(usize, [f64; 2])> {
    let along = along_of(rect, side);
    m.slots
        .iter()
        .zip(&m.rects)
        .zip(&m.ranges)
        .zip(&m.parts)
        .find_map(|(((s, (_, r)), range), &k)| {
            (*s == slot && along_of(*r, side) == along).then_some((k, *range))
        })
}

/// The sheet's faces (each chart's core, the strips, the corners, then the star faces), their
/// kernel nets in their charts' (s, t) (the star faces, which are not measured, have none), per tie
/// the faces along its side, per face whether it is a corner face, and per net its chart.
#[allow(clippy::type_complexity)]
fn assemble(
    fitted: &TSpline,
    sides: &[(usize, Side, usize)],
    work: &[SideWork],
    made: &[SideFaces],
) -> Result<(
    Vec<SheetFace>,
    Vec<Net>,
    Vec<Vec<Along>>,
    Vec<bool>,
    Vec<usize>,
)> {
    let all: Vec<((usize, Side), Vec<f64>)> =
        work.iter().flat_map(|w| w.cuts.iter().cloned()).collect();
    let pf = fitted
        .attached_pieces_on(sides, &all)
        .map_err(|e| cage(&e))?;
    // each corner face as the cage has it, unsplit: the base the two sides' changes are made on
    let whole = fitted
        .attached_pieces_on(sides, &[])
        .map_err(|e| cage(&e))?;
    let mut faces: Vec<(usize, Unkeyed)> = Vec::new();
    let mut nets = Vec::new();
    let mut along: Vec<Vec<Along>> = work.iter().map(|_| Vec::new()).collect();
    let mut corner_faces: Vec<usize> = Vec::new();
    // Each face's chart, rectangle and surface, keyed once all are made. The pieces' curves are
    // their iso-curve segments; the rounding of these constructions is not counted yet (the edges
    // keep the body's tolerance).
    let mut push = |chart: usize,
                    rect: [[f64; 2]; 2],
                    net: Net,
                    faces: &mut Vec<(usize, Unkeyed)>|
     -> Result<usize> {
        faces.push((
            chart,
            Unkeyed {
                surface: nurbs_from_surface(&net).map_err(|e| assembling(e, None))?,
                sheet: rect,
                cut: SideCut::Iso,
                rounding: None,
            },
        ));
        nets.push(net);
        Ok(faces.len().saturating_sub(1))
    };
    for cp in &pf {
        for core in &cp.core {
            let net = surface_from_tensor(&core.surface).map_err(|e| assembling(e, None))?;
            push(cp.chart, core.rect, net, &mut faces)?;
        }
    }
    for (sf, on) in made.iter().zip(along.iter_mut()) {
        for (n, slot) in sf.slots.iter().enumerate() {
            if *slot != Slot::Strip {
                continue;
            }
            let (Some(&(chart, rect)), Some(f), Some(&k), Some(&range)) = (
                sf.rects.get(n),
                sf.faces.get(n),
                sf.parts.get(n),
                sf.ranges.get(n),
            ) else {
                return Err(Error::Argument);
            };
            on.push((push(chart, rect, f.clone(), &mut faces)?, k, range));
        }
    }
    for cp in &pf {
        let chart = cp.chart;
        for (name, list) in &cp.corners {
            cancelled()?;
            let [s_side, t_side] = *name;
            let at = |side: Side| {
                work.iter()
                    .position(|w| w.run.part_of(chart, side).is_some())
            };
            let (Some(ia), Some(ib)) = (at(t_side), at(s_side)) else {
                return Err(Error::Internal(format!(
                    "{OP}: a corner of a side not attached"
                )));
            };
            let (Some(wa), Some(wb), Some(ma), Some(mb)) =
                (work.get(ia), work.get(ib), made.get(ia), made.get(ib))
            else {
                return Err(Error::Argument);
            };
            let frame = corner_frame(*name);
            // which end of each side's run the corner is (the end whose part there is on `side`:
            // a run meeting itself has both its ends at the corner), and that end's part
            let end = |w: &SideWork, side: Side| -> (Slot, bool) {
                let low = corner_name(&w.run, 0) == Some((chart, *name))
                    && end_part(&w.run, 0).is_some_and(|p| p.chart == chart && p.side == side);
                let part = end_part(&w.run, usize::from(!low));
                let slot = if low {
                    Slot::CornerLow
                } else {
                    Slot::CornerHigh
                };
                (slot, part.is_some_and(|p| p.reversed))
            };
            let ((slot_a, rev_a), (slot_b, rev_b)) = (end(wa, t_side), end(wb, s_side));
            // each side's own version of the corner face, in the corner's frame
            let version = |m: &SideFaces, slot: Slot| -> Result<Vec<Net>> {
                m.slots
                    .iter()
                    .zip(&m.faces)
                    .filter(|(s, _)| **s == slot)
                    .map(|(_, f)| to_frame(f, frame))
                    .collect()
            };
            let at_corner = |e: Error| explained_at(e, Some((chart, *name)));
            let a = joined(version(ma, slot_a)?, Direction::U, frame.neg_u != rev_a)
                .map_err(at_corner)?;
            let b = joined(version(mb, slot_b)?, Direction::V, frame.neg_v != rev_b)
                .map_err(at_corner)?;
            let base = whole
                .iter()
                .find(|p| p.chart == chart)
                .and_then(|p| p.corners.iter().find(|(c, _)| c == name))
                .and_then(|(_, l)| l.first())
                .ok_or_else(|| Error::Internal(format!("{OP}: a corner face without its cage")))?;
            let c = to_frame(
                &surface_from_tensor(&base.surface)
                    .map_err(|e| assembling(e, Some((chart, *name))))?,
                frame,
            )?;
            // the factor each version carries along its edge, turned as its faces are (each piece
            // turned exactly when `joined` reverses their order), on the edge's own degree
            let scale =
                |m: &SideFaces, slot: Slot, turned: bool| -> Result<Option<CurveFunction>> {
                    let pieces: Vec<(Option<&CurveFunction>, [f64; 2])> = m
                        .slots
                        .iter()
                        .zip(&m.scales)
                        .filter(|(s, _)| **s == slot)
                        .map(|(_, (f, range))| (f.as_ref(), *range))
                        .collect();
                    version_scale(&pieces, turned).map_err(status)
                };
            let scale_a = scale(ma, slot_a, frame.neg_u != rev_a)?;
            let scale_b = scale(mb, slot_b, frame.neg_v != rev_b)?;
            // each side's order at the corner: its end piece's (the side's own on a side of one
            // order), as its corner was solved
            let at_corner = |m: &SideFaces, slot: Slot| -> Result<usize> {
                let end = if slot == Slot::CornerLow {
                    m.orders.first()
                } else {
                    m.orders.last()
                };
                end.copied().ok_or_else(|| {
                    Error::Internal(format!("{OP}: a corner face without its order"))
                })
            };
            let block = corner_block(
                &a,
                &b,
                &c,
                at_corner(ma, slot_a)?,
                at_corner(mb, slot_b)?,
                [scale_a.as_ref(), scale_b.as_ref()],
            )
            .map_err(|e| assembling(e, Some((chart, *name))))?;
            let face = from_frame(&block.surface, frame)?;
            let domain = fitted
                .chart_domain(chart)
                .ok_or_else(|| Error::Internal(format!("{OP}: a corner of no chart")))?;
            for p in list {
                let net = if list.len() == 1 {
                    face.clone()
                } else {
                    let [[s0, s1], [t0, t1]] = p.rect;
                    extract_patch(&face, Rectangle::new(s0, s1, t0, t1))
                        .map_err(|e| assembling(e, Some((chart, *name))))?
                };
                let k = push(chart, p.rect, net, &mut faces)?;
                corner_faces.push(k);
                if touches(p.rect, t_side, domain) {
                    let found = range_of(ma, slot_a, p.rect, t_side);
                    if let (Some(on), Some((part, range))) = (along.get_mut(ia), found) {
                        on.push((k, part, range));
                    }
                }
                if touches(p.rect, s_side, domain) {
                    let found = range_of(mb, slot_b, p.rect, s_side);
                    if let (Some(on), Some((part, range))) = (along.get_mut(ib), found) {
                        on.push((k, part, range));
                    }
                }
            }
        }
    }
    let in_corner = (0..faces.len())
        .map(|k| corner_faces.contains(&k))
        .collect();
    let charts: Vec<usize> = faces.iter().map(|(c, _)| *c).collect();
    let faces = fitted.keyed_chart_faces(faces).map_err(|e| cage(&e))?;
    Ok((faces, nets, along, in_corner, charts))
}

// ---- step 7: the seams and the flips --------------------------------------------------------

/// The sense the sheet's natural normal is measured in so it agrees with the neighbour's
/// natural normal across a G1 seam: the sheet's normal `S_s × S_t` is `-τ ε σ` times the
/// face's, `τ` +1 at a T side (−1 at an S side, where `S_s × S_t = -S_along × S_across`), `ε` +1
/// at a low side (the sheet lies towards increasing cross parameter), `σ` +1 where the side
/// runs with the face's loop (the face lies left of its loop, so into the face is
/// `n × t_loop`).
fn sheet_sign(side: Side, edge_with_side: bool, loop_with_edge: bool) -> f64 {
    let t_side = matches!(side, Side::T0 | Side::T1);
    let sigma = edge_with_side == loop_with_edge;
    if (!t_side) ^ side.is_high() ^ !sigma {
        1.0
    } else {
        -1.0
    }
}

/// The side's range along it of the rectangle `rect`.
fn along_of(rect: [[f64; 2]; 2], side: Side) -> [f64; 2] {
    match side {
        Side::S0 | Side::S1 => rect[1],
        Side::T0 | Side::T1 => rect[0],
    }
}

/// Step 7 for one tie: its seam measured at stations of each face along its side against the
/// face its edge continues (the kernel's continuity query), and its flips. The seam is exact
/// when the order is G0, or when every edge's field is the neighbour's own, no real fade
/// happened inside the side (`SideTargets::faded`) and each corner holds fully. A corner face is
/// measured at more stations (`CORNER_STATIONS`).
#[allow(clippy::too_many_arguments)]
fn measure_side(
    tie: &Tied<'_>,
    w: &SideWork,
    targets: &SideTargets,
    faces: &[SheetFace],
    nets: &[Net],
    in_corner: &[bool],
    on: &[Along],
    eases: &[[f64; 2]],
) -> Result<(SideSeam, Vec<Flip>)> {
    let corners = targets.corners;
    // every edge above G0 has the neighbour's own field (with one order, every edge); the eases
    // where the order changes are not counted, as corners fading to G0 are not (module notes)
    let exact = w.order == 0
        || (!targets.faded
            && corners.iter().flatten().all(CornerHold::full)
            && w.edges
                .iter()
                .filter(|e| e.order > 0)
                .all(|e| e.field.as_ref().is_some_and(|f| f.kind.is_exact())));
    // per face along the side: its edge and the part of the edge it covers
    let mut jobs = Vec::new();
    for &(fi, part, [lo, hi]) in on {
        let (Some(_), Some(net), Some(part)) = (faces.get(fi), nets.get(fi), w.run.parts.get(part))
        else {
            return Err(Error::Internal(format!(
                "{OP}: a face index past the faces"
            )));
        };
        let k = edge_holding(w, lo, hi)?;
        let (Some(ew), Some(&u0), Some(&u1)) =
            (w.edges.get(k), w.splits.get(k), w.splits.get(k + 1))
        else {
            return Err(Error::Argument);
        };
        let fraction = |u: f64| {
            let [f0, f1] = ew.field_range;
            let f = params::fraction(field_param(ew, [u0, u1], u), f0, f1);
            // the edge's own direction and the field's
            if ew.with_side == ew.field_with_side {
                f
            } else {
                params::one_less(f)
            }
        };
        // a corner face at stations of thirds and halves of it (h/3, h/2 and h among them)
        let stations = if in_corner.get(fi).copied().unwrap_or(false) {
            CORNER_STATIONS
        } else {
            MEASURE_STATIONS
        };
        jobs.push((
            k,
            [fraction(lo), fraction(hi)],
            net,
            stations,
            (part.side, part.reversed),
            [lo, hi],
        ));
    }
    let Tied::Edges(tie) = tie else {
        return measure_curves(w, &jobs, exact, corners);
    };
    let (body, order) = Body::from_record(tie.target, true)?;
    let (chart, side, ord) = (w.run.chart, w.side, w.order);
    with_body(OP, &body, |k, b| {
        let mut seam = SideSeam {
            chart,
            side,
            exact,
            gap: 0.0,
            angle: 0.0,
            curvature: 0.0,
            corners,
            join_mismatch: 0.0,
            turned_back: [0, 0],
            tight_corners: None,
            ease_angle: 0.0,
            ease_curvature: 0.0,
            band: None,
        };
        for (e, part, net, stations, (face_side, reversed), run_range) in &jobs {
            k.check_cancelled(OP)?;
            let Some(ew) = w.edges.get(*e) else {
                continue;
            };
            let Some(n) = &ew.neighbour else {
                continue;
            };
            let Link::Edge(edge_at) = ew.link else {
                continue;
            };
            let (eid, fid) = match (
                crate::order::edge(&order, edge_at),
                crate::order::face(&order, n.face),
            ) {
                (Ok(x), Ok(y)) => (x, y),
                (Err(err), _) | (_, Err(err)) => return Ok(Err(err)),
            };
            let Some(curve) = solidcore::topology::edge::curve(b, eid)? else {
                continue;
            };
            let interval = solidcore::topology::edge::interval(b, eid)?;
            let Some(surface) = b.face(fid)?.surface.as_ref() else {
                continue;
            };
            let sheet =
                solidcore::surface::surface::Surface::from(BSplineSurface::from_gw_nurb(net));
            // the face's own side, which the run may go along against its chart's own direction
            let sign = sheet_sign(*face_side, ew.with_side != *reversed, n.forward);
            let measured = continuity_over_surfaces(
                k,
                curve,
                interval,
                *part,
                [(&sheet, sign), (surface, 1.0)],
                *stations,
            )?;
            for st in measured {
                seam.gap = seam.gap.max(st.measure.gap);
                // each edge measured at its own order (module notes, Per-edge orders); a station
                // inside an ease at an order change is reported apart
                let at = params::relabel(st.edge_fraction, *part, *run_range);
                let eased = eases.iter().any(|&[a, b]| a < at && at < b);
                let (angle, curvature) = if eased {
                    (&mut seam.ease_angle, &mut seam.ease_curvature)
                } else {
                    (&mut seam.angle, &mut seam.curvature)
                };
                if ew.order >= 1 {
                    *angle = angle.max(st.measure.normal_angle);
                }
                if ew.order >= 2 {
                    if let Some(&jump) = st.measure.jumps.first() {
                        *curvature = curvature.max(jump);
                    }
                }
            }
        }
        let mut flips = Vec::new();
        if ord >= 1 {
            for ew in w.edges.iter().filter(|e| e.order >= 1) {
                let Some(n) = &ew.neighbour else {
                    continue;
                };
                let Some(&other) = ew.faces.iter().find(|&&f| f != n.face) else {
                    continue;
                };
                let at = ew.curve.derivs(ew.middle, Span::Left, 0)?;
                let Some(at) = at.first() else {
                    continue;
                };
                let Some(into) = solidcore::query::line_unit_direction(n.into) else {
                    continue;
                };
                let (fa, fb) = match (
                    crate::order::face(&order, n.face),
                    crate::order::face(&order, other),
                ) {
                    (Ok(x), Ok(y)) => (x, y),
                    (Err(err), _) | (_, Err(err)) => return Ok(Err(err)),
                };
                let pa = solidcore::query::api_queries::face_internal_point(k, b, fa)?;
                let pb = solidcore::query::api_queries::face_internal_point(k, b, fb)?;
                let Link::Edge(edge_at) = ew.link else {
                    continue;
                };
                flips.push(Flip {
                    chart,
                    side,
                    edge: edge_at,
                    faces: [n.face, other],
                    at: [at.x, at.y, at.z],
                    into: [into.x, into.y, into.z],
                    points: [[pa.x, pa.y, pa.z], [pb.x, pb.y, pb.z]],
                    pinned: n.pinned,
                });
            }
        }
        Ok(Ok((seam, flips)))
    })?
}

/// One face's seam job of [`measure_side`]: the link it lies along, the part of the link's
/// interval, the face, its stations and its side of the run (the side and whether the run goes
/// against its chart).
type SeamJob<'n> = (usize, [f64; 2], &'n Net, usize, (Side, bool), [f64; 2]);

/// Step 7 for a side tied to curves: its gap at the stations of each face along it, from the
/// curve to the face (the kernel's `gap_over_surface`: a curve has no face to compare with). G0
/// holds by construction, so the seam is exact; it has no angle, curvature or flip.
fn measure_curves(
    w: &SideWork,
    jobs: &[SeamJob<'_>],
    exact: bool,
    corners: [Option<CornerHold>; 2],
) -> Result<(SideSeam, Vec<Flip>)> {
    let gap = crate::session::run(OP, |k| {
        let mut gap = 0.0_f64;
        for (e, part, net, stations, _, _) in jobs {
            k.check_cancelled(OP)?;
            let Some(ew) = w.edges.get(*e) else {
                continue;
            };
            let curve =
                solidcore::curve::curve::Curve::from(BSplineCurve::from_gw_nurb(3, &ew.curve));
            let [a, b] = range_of_curve(&ew.curve);
            let sheet =
                solidcore::surface::surface::Surface::from(BSplineSurface::from_gw_nurb(net));
            for g in gap_over_surface(
                k,
                &curve,
                Extent1d::from_min_max(a, b),
                *part,
                &sheet,
                *stations,
            )? {
                gap = gap.max(g);
            }
        }
        Ok(gap)
    })?;
    Ok((
        SideSeam {
            chart: w.run.chart,
            side: w.side,
            exact,
            gap,
            angle: 0.0,
            curvature: 0.0,
            corners,
            join_mismatch: 0.0,
            turned_back: [0, 0],
            tight_corners: None,
            ease_angle: 0.0,
            ease_curvature: 0.0,
            band: None,
        },
        Vec::new(),
    ))
}

// ---- parameter arithmetic ---------------------------------------------------------------------

/// Parameter bookkeeping: affine maps between intervals (a fraction of an interval and back,
/// `1 - f`, the middle, knots turned round), the length of a knot span (a fade
/// length, in parameter units), and the knots of a sampled field (affine images of `j / n`). No
/// geometric quantity of a body: those are the kernel's (`srf_attach`).
mod params {
    #![allow(
        clippy::float_arithmetic,
        reason = "affine maps of parameters along a side or an edge, and knot spans, not geometric quantities (docs/layers.md)"
    )]

    /// `a` at `f = 0`, `b` at `f = 1`, exactly, and the affine value between.
    pub(super) fn lerp(a: f64, b: f64, f: f64) -> f64 {
        if f == 0.0 {
            a
        } else if f == 1.0 {
            b
        } else {
            a + (b - a) * f
        }
    }

    /// `u`'s fraction of `[a, b]`: exactly 0 at `a` and 1 at `b`.
    pub(super) fn fraction(u: f64, a: f64, b: f64) -> f64 {
        if u == a {
            0.0
        } else if u == b {
            1.0
        } else {
            (u - a) / (b - a)
        }
    }

    /// Whether `x` and `y` of a side's interval `[u0, u1]` differ by no more than its maps' rounding.
    pub(super) fn rounding(x: f64, y: f64, [u0, u1]: [f64; 2]) -> bool {
        (x - y).abs() <= super::KNOT_REACH * (u0.abs() + u1.abs())
    }

    /// `x` of the interval `from` mapped affinely onto `to`: the interval's ends exactly, and an
    /// inner value kept within `to` (the map's rounding could carry it past an end, out of the
    /// knots' order).
    pub(super) fn relabel(x: f64, from: [f64; 2], to: [f64; 2]) -> f64 {
        if x == from[0] {
            to[0]
        } else if x == from[1] {
            to[1]
        } else {
            let y = to[0] + (x - from[0]) / (from[1] - from[0]) * (to[1] - to[0]);
            y.max(to[0].min(to[1])).min(to[0].max(to[1]))
        }
    }

    /// `1 - f`.
    pub(super) fn one_less(f: f64) -> f64 {
        1.0 - f
    }

    /// `1 / k`: a closed run's scale between its wrap pair's homogeneous columns, the other way.
    pub(super) fn inverse(k: f64) -> f64 {
        1.0 / k
    }

    /// `v` moved by the span from `a` to `b`: one cage span from a vertex, the way `b` lies.
    pub(super) fn one_span(v: f64, a: f64, b: f64) -> f64 {
        v + (b - a)
    }

    /// `|a - b|`.
    pub(super) fn gap(a: f64, b: f64) -> f64 {
        (a - b).abs()
    }

    /// The middle of `[a, b]`.
    pub(super) fn mid(a: f64, b: f64) -> f64 {
        a + (b - a) / 2.0
    }

    /// The knots of a parameter turned round: reversed and negated (exact).
    pub(super) fn turned_round(k: &[f64]) -> Vec<f64> {
        k.iter().rev().map(|x| -x).collect()
    }

    /// The length of the knot span of `lines` (increasing) that holds `u`: at a line, the
    /// shorter of the two spans there; `None` with no span of positive length.
    pub(super) fn span_at(lines: &[f64], u: f64) -> Option<f64> {
        lines
            .windows(2)
            .filter_map(|w| match w {
                [a, b] if *a <= u && u <= *b && b > a => Some(b - a),
                _ => None,
            })
            .reduce(f64::min)
    }

    /// The clamped knots of `n` degree-`p` functions on `[a, b]`, the inner knots even.
    pub(super) fn clamped_uniform(a: f64, b: f64, n: usize, p: usize) -> Vec<f64> {
        let spans = n.saturating_sub(p);
        let mut out = vec![a; p + 1];
        for j in 1..spans {
            out.push(a + (b - a) * (j as f64 / spans as f64));
        }
        out.extend(std::iter::repeat_n(b, p + 1));
        out
    }
}

#[cfg(test)]
mod tests;
