//! Fill: a picked rim, one
//! closed loop of edges round an opening, with the loops of its holes, made into a T-spline
//! atlas laid out for it, its starting shape, the ties that attach its sides to the rim and the
//! holes, and the filled sheet as a body of its own or sewn into the rim's body.
//!
//! Sequencing only: every point, direction and length comes from a kernel call
//! (docs/layers.md §4), and the affine maps of an edge's interval from `atlas_layout`'s
//! `interval_at` and `fraction_in`.
//!
//! **The sequence** ([`fill_start`], [`filled_sheet`]):
//! 0. **The marks** ([`FillRim::marks`]; the `marks` module): each place the
//!    user marks on the rim made a loop vertex of its class, on a copy of the body cut there by
//!    `trim::split_edges`; the steps below run on that copy's loops.
//! 1. **The loops**: the rim's and each hole's chain of edges from the body's record, the
//!    opening's links numbered the rim's first and then each hole's ([`FillRim::holes`]), each
//!    loop read as follows. With holes, the kernel's `loop_nesting` must find the rim first and
//!    every hole inside it, clear of the others, running the other way round (the order
//!    [`rim_loops`] gives); otherwise the fill is refused as [`rim_loops`] refuses the pick. The
//!    chain's edges come from the body's record, each its curve as an exact
//!    homogeneous spline on its interval, read as the attachment reads it
//!    (`tspline_attach::edge_curve`: a circle or ellipse with no NURBS form converted exactly,
//!    `chain::conic_nurbs`, its spline's parameter the record's angle only at its knots), the
//!    chain closed (each edge's end the next one's start). Loop vertex `k` is the start of link
//!    `k`. A place on a link is the affine image of its fraction in the spline's parameter; a cut
//!    on the record edge there is asked at the record's parameter of that point (a converted
//!    conic's angle, `chain::conic_angle`), so the cut and the cage's place are one point.
//! 2. **Each vertex's turn**: where the two edges bound one face of the body, the kernel's
//!    `rim_turn_on_face`, measured in that face's tangent plane at the vertex (its partials read
//!    on the outgoing edge's pcurve there): never a fold. Elsewhere the kernel's `rim_turn` from
//!    the two edges' tangents and the rim's vector area (`rim_turn::loop_area`), a hole's vertices
//!    too (its turn is the opening's there). Both against Fill's corner band (135°); a hole's
//!    vertex is also a corner where the hole's own outline turns by less (`rim_turn::hole_corner`:
//!    a hexagonal island's corners, where the opening turns 240°). At a fold (the rim passing from
//!    one face to another across an edge of the body) the turn is what the faces round the vertex
//!    leave of a whole turn (`rim_turn::unfolded_turn`), read where they are one fan between the
//!    rim's two edges (`fan_at`: a sheet, whose rim edges have one face each), and the vertex's
//!    bisector is the fold's (`rim_turn::fold_bisector`). On a solid the rim's edges have faces on
//!    both sides of it, two fans, and nothing says which the opening continues: refused. A cusp, a
//!    slit or such a fold is refused naming the vertex. A class given for a corner or a
//!    straight point ([`FillRim::marks`], [`FillRim::classes`]) is taken as given, but for a
//!    corner given where the opening does not turn (θ ≥ 180°: the rim runs on smoothly, or turns
//!    back into the opening), which is a **turn of the grid** ("the grid turns here":
//!    `layout::Class::Turn`): a split point of the layout goes on it (r = 2, a kink whose
//!    bisector halves its 180°), never a region corner. A region corner there would be θ:
//!    its face's two sides would leave it in one direction (a flat corner, which the surface
//!    check's test #1 refuses at the check's angle, `ANG_TOL_DEG`, the one `rim_turn` snaps a
//!    smooth vertex to 180° by) or fold back past it. Measured on a stadium window in a cylinder
//!    with its four smooth vertices made corners: one chart, each corner face flat (test #1 failed
//!    four times), and at G1 two of its sides folded over against the face (179.97°). So a rounded
//!    rectangle marked at its four bends is the O-grid turning there: a star point inside each
//!    bend and rows along the straight sides.
//! 3. **The layout**: `solidcore_nurbs::layout::opening_layout` on the classes, turns and
//!    the kernel's arc lengths (`chain::ARC_TOL`, as the attachment's split points measure them),
//!    its largest fan 8; with holes, on the seams' ends the kernel's `opening_seams` picks from the
//!    loops' vertices (one hole: the ring's start pair; more: the seams O–H1, …, Hh–O); a split
//!    point it asks about is a cut on the record edge at the affine image of its place, answered
//!    by `trim::edge_cut_lands`. A turn of the grid that no split point of the layout
//!    lands on is refused by the layout, naming its vertex (listed with its point). A layout
//!    corner where the opening does not turn is a defect (step 2 makes such a place a turn).
//! 4. **The atlas**: `atlas_layout::fill_plan` at the spans and degree asked (at least
//!    [`TANGENT_STAR_SPANS`] where an edge asks Tangent and the layout has a star point; raised to
//!    the ring rule's least where the layout needs it, the O-grid's and the lens's 3 for a cubic; sizes
//!    refused by name before anything is built), the loop's points evaluated where the plan puts
//!    them, the plan seated on them where a column runs across to another loop (its spans
//!    raised for corners there, smooth kinks' `λ` taken to the column's speed,
//!    `FillPlan::seated`), and the cage made there.
//!    **More spans for a flat fill** ([`sheet_of`]). At 2 spans an L's grid has few points free to
//!    move, and its start can stay folded whatever they do (26 of 60 random L's joined by position; at
//!    3 spans 2, at 4 one). So a flat fill with at most one hole whose sheet is not sound is made
//!    again at 3 spans, then 4, and the first sound one kept; Replace does the same. One that is sound
//!    keeps the spans asked, and so does one with more holes, whose grids take seconds each. A cage
//!    given back keeps its own spans, so editing such a fill later works on the grid it was made with.
//!    **The room across** (`slow_to_the_room`). A smooth kink's `λ` is at most the way to the
//!    opening's middle over its knot units (`FillPlan::seated`), which in a long opening is mostly
//!    the way along it: a window 150 × 49 gave its kinks 9 where 4 is the mean speed across, and the
//!    fill stood 2 off a cylinder of radius 25. So where the edge asks G1 or G2, `λ` is also at
//!    most the speed of the arc that leaves the neighbour there and lands on the rim straight across
//!    (the kernel's `speed_across`), over the knot units from rim to rim. That is the pull a sheet
//!    continuing a round face needs, no constant in it. At G0 nothing turns the sheet, and `λ`
//!    stays. A round opening's two rooms are one within a few percent, so it barely changes.
//!    Replace fits its start to the face it replaces and keeps its `λ`.
//!    **On a cage given back** ([`fill_on`], [`fill_start_on`], [`fill_ruled_on`]) the layout is
//!    made at the spans that cage was laid out with ([`laid_spans`]), never the rim's orders'
//!    choice again: the raise depends on the orders, and the stops and split points are places on
//!    the cage, so an edge's order changed later must not lay the ties out for another grid.
//! 5. **The ties**: per run of a loop, its chain (its loop's edges from the run's start vertex,
//!    in loop order; the attachment pairs the side's way round itself, a hole's closed run too),
//!    its stops by chain vertex
//!    (`TieLayout::stops`), its kinks on chain vertices with the kernel's `kink_bisector`
//!    (`TieLayout::bisect`), its order the highest of its edges' and an order per edge where they
//!    differ (`EdgeOrders`), and the pins on its edges.
//! 6. **Pass 1 of the start**: the attach rule at G0 must leave the cage as the plan made it
//!    (uniform charts: it does; refused by name otherwise); each run's edge row fitted at G0 to the
//!    rim at the run's stations (`fit_sides_on`), the rim read where the attachment reads it: the
//!    chain's vertices placed on the run by arc length between stops (`chain::split_points_pinned`),
//!    each edge's map affine; then `start_roles` (the frames following the inner row, each kink's
//!    inner point at `e + λ b`, `b` the kernel's bisector, at a split point inside an edge the
//!    in-plane normal of the edge's tangent there) and `start_solve`. A start that lies in a plane
//!    and folds there is opened (`TSpline::unfolded`): the solve smooths the grid and nothing in it
//!    keeps a square from turning over, so in an L or round a hole near a side a flat fill ran back
//!    over itself, its rim, seams and volume right and only its area too large. The sheet kept open
//!    is the one the attachment makes along the sides joined by position (`ExactRim`). Where an
//!    edge asks G1 or G2 the neighbours can take the fill out of its rim's plane, so there the start
//!    stays as solved, and only where the sheet it leads to turns over is pass 2 made again from an
//!    opened start, itself opened, and kept if that sheet does not (`start_pass_two`).
//! 7. **Pass 2 and the sheet** ([`filled_sheet`]): every attachment a fill or a replacement makes,
//!    new, rebased or built again, takes every side Spread at every order
//!    (`tspline_attach::Band::Spread`, what an attachment takes unless a thin band is asked for), and
//!    no thin band can be asked for: so a fill keeps its shape when it is edited. Each side's pull
//!    follows the cage's free row all along it, as every attached side's does (the kernel's `targets`
//!    notes, The pull between vertices): read at the split points alone, a long side took their pull
//!    over cells a quarter as deep, and the sheet folded. The cage saved
//!    and its offsets measured on are the cage the sheet is built from. Where some edge asks G1 or
//!    G2, the attachment
//!    (`attached_sheet_ordered`) locks and fits its rows from pass 1's free rows, the start is
//!    solved again with those held (`locked_roles`), and the attachment made on it at the asked
//!    orders; at G0 everywhere the attachment is made on pass 1's start. The body is not changed.
//!    **Pass 2's rows at G2 where G1 is asked** ([`start_pass_two`]): at G1
//!    pass 2 held only the rim's tangent plane, its first row pass 1's free row turned into the
//!    neighbour's tangent plane at full length, and the start solved round it ran straight out
//!    along that plane before it turned: a filled window of a curved face rose off it (a 49 × 49
//!    window in a cylinder of radius 25: 36.9 from the axis at G1, 25.4 at G2). Built at G2 the
//!    rows also follow the neighbour's curvature, so the start continues the face; the attachment
//!    is then made at the orders asked, and the seams are as G1 asks. Where that start cannot be
//!    had (the G2 attachment refused or failed, or its attach rule would refine the cage past
//!    the asked orders' rule, so the cage's points would not be the start's) the start is pass 2
//!    at the asked orders, as before: the G2 rows only seed the shape, so they never turn a fill
//!    into a refusal. So too where an opened start stays folded on them: on a ring of 3 squares across
//!    they hold every point. **The start's roles are the asked orders'** on either path: the points the
//!    attachment at the asked orders locks are held, the rest free, never the G2 rows' locks (a
//!    Tangent side's first inner row is free, as an attachment leaves it). Taking the G2
//!    rows' locks held every column of a cage two spans across once a split gave each side its own
//!    first inner column: no free point, no offset kept, and the shape lost at the split.
//! 8. **The result** ([`fill`]): the sheet's faces made one record
//!    ([`crate::tspline_sheet::sheet_record`]); with Join off that record is the result, a body of
//!    its own. With Join on, the target's rim edges are split where the sheet's sides along them
//!    break (`trim::split_edges`), the split target and the sheet put side by side in one record
//!    and sewn (`stitch::stitch`, which glues a lid on a solid's pocket rim and fills the pocket,
//!    `close_onto_shared_edges`) under `history::recorded_into`, the rim and the sheet checked glued
//!    to each other along every edge, and the
//!    history composed with the split's. The `join` module notes say how.
//!
//! The picked edges are made the opening's loops first by [`rim_loops`]: the rim and its holes,
//! told apart by the kernel's `loop_nesting`, refusing an open chain, a branch,
//! several openings, a hole within a hole and loops it cannot place; [`rim_on_one_body`] refuses a
//! rim over several bodies.
//!
//! **A cage the user shaped or edited**: [`fill_on`] attaches such a cage with the
//! fill's own ties (its locked points fitted to the rim again, its free points kept) and makes the
//! result as [`fill`] does; [`fill_start_on`] solves the start on its T-mesh and atlas, so the app
//! measures its offsets (absolute − start) on the cage as it now is. Either refuses a cage whose
//! charts or sides are not the rim's layout's.
//!
//! **Replace** (the `replace` module, [`replace`]): a face's own loops laid
//! out as a rim and its holes in a face mode of the steps above (turns and bisectors in the face's
//! tangent plane, no nesting asked), the start fitted to the face through ψ, and the sheet sewn in
//! where the face was (the `join` module's `sewn_replaced`).
//!
//! Every step polls the current cancel token ([`crate::cancel`]).
//!
//! Not upstream. Deviations: a fold on a solid is refused even with a class given (above). Loops the nesting
//! cannot place are refused with a tip rather than taken as picked: a wrong layout is worse than a
//! clear refusal. A loop with one
//! corner (the corner ring) is refused when it is laid out, with a tip (add
//! a split point, or make a second corner): the atlas does not build rings that turn round
//! their hole yet, and the run that meets itself is not wired in the attachment. A layout the rim's
//! lengths cannot take names the loop's vertices by number, which the refusal lists with their
//! points.

use std::collections::BTreeSet;

use solidcore::nurbs::crv_basic::Curve as NurbsCurve;
use solidcore::nurbs::crv_geom::ToleranceKind;
use solidcore::nurbs::knots::Side as Span;
use solidcore::nurbs::srf_attach::chain;
use solidcore::nurbs::srf_attach::loops::kink_bisector;
use solidcore::query::face_chart::natural_normal;
use solidcore::query::loop_nesting::{loop_nesting, opening_seams, Nesting, SeamPick};
use solidcore::query::rim_turn::{
    along_loop, fold_bisector, hole_corner, loop_area, rim_turn, rim_turn_on_face, speed_across,
    unfolded_turn, FaceCorner, RimTurn, CORNER_BAND_DEG,
};
use solidcore::surface::surface::assert_valid::grid_has_non_monotonic_points_to_rounding;
use solidcore::Vec3;
use solidcore_nurbs::layout::{
    opening_layout, Class, Family, Lands, Layout, LoopPos, LoopVertex, Seam, MAX_HOLES,
    MAX_LOOP_VERTICES,
};
use solidcore_nurbs::tspline::atlas_layout::{
    fill_plan, fraction_in, interval_at, interval_speed, runs_with_loop, FillPlan, MAX_SPANS,
};
use solidcore_nurbs::tspline::attach::{RunFit, SheetRun, Side};
use solidcore_nurbs::tspline::start::{KinkColumn, Role};
use solidcore_nurbs::tspline::unfold::{RimAt, RimPlace};
use solidcore_nurbs::tspline::{SplineError, TSpline};
use solidcore_record::brep::{Brep, Loop, Surface};
use solidcore_record::Vec3 as PlainVec3;

use crate::body::Body;
use crate::error::status;
use crate::eval_surface::ExactSurface;
use crate::pcurve;
use crate::trim::{edge_cut_lands, Lands as CutLands};
use crate::tspline_attach::{
    attached_sheet_of_start, edge_curve, edge_uses, into_face, pcurve_curve, AttachedSheet,
    EdgeOrders, Tie, TieLayout, Tied, Told,
};
use crate::{Error, Result};
use solidcore_nurbs::tspline::SplitReport;

mod join;
mod marks;
mod replace;

pub use join::{fill, fill_on, rim_loops, rim_on_one_body, FillBody, Glued, RimLoops};
pub use marks::RimMark;
pub use replace::{
    replace, replace_on, replace_ruled_on, replace_start_on, ReplaceBody, ReplaceFace, ReplaceFit,
};

/// The kind Fill's refusals are declined with.
const KIND: &str = "tspline_fill";
/// The least spans of a layout with a star point where an edge asks Tangent (module notes, step 4).
/// Not a need of the attachment: a Tangent side attaches beside a star point 3 squares in (a
/// Curvature fill changed to Tangent keeps its 3 spans). It sets how fine a new fill's cage is, and
/// so its shape, and the shapes Tangent fills are measured to give (the curved windows' test) are
/// this grid's.
const TANGENT_STAR_SPANS: usize = 4;
/// The most spans a flat fill is given where fewer leave it folded (module notes, step 4).
const FLAT_SPANS: usize = 4;
/// Fill's largest fan: 8 corners round one star point, more cut in two.
const LARGEST_FAN: usize = 8;

/// A rim to fill (module notes).
#[derive(Clone, Debug)]
pub struct FillRim<'a> {
    /// The body the rim's edges are on.
    pub body: &'a Body,
    /// The rim's loop: record edge indices in order round the opening, each with whether the loop
    /// runs along the edge's own direction; closed.
    pub chain: Vec<(usize, bool)>,
    /// The opening's holes, each a closed loop of record edges as `chain` is, running
    /// the other way round the opening (the opening on its left), as [`rim_loops`] gives them;
    /// none for an opening with no hole. The opening's links are numbered `chain`'s first, then
    /// each hole's in turn, for `orders` and `classes` (numbered before the marks cut them).
    pub holes: Vec<Vec<(usize, bool)>>,
    /// The order of every edge not in `orders`: 0 (G0), 1 (G1) or 2 (G2).
    pub order: usize,
    /// An order per link of the opening (by its number, `holes`), where it differs from `order`.
    pub orders: Vec<(usize, usize)>,
    /// Pinned neighbour faces, as [`Tie::pins`].
    pub pins: Vec<(usize, usize)>,
    /// Places the user marks on the rim's edges, each a corner or a straight point (the `marks`
    /// module): each made a loop vertex of its class, cutting its edge where it lies inside it.
    /// What the app gives (an edge by its name, a point on it).
    pub marks: Vec<RimMark>,
    /// Classes given loop vertices by number (vertex `k`, the start of link `k`, numbered as the
    /// links are), as `marks` at the vertices: taken as given (a corner where the opening does not
    /// turn a turn of the grid, module notes, step 2); a cusp, a slit or a fold is refused whatever
    /// is given. A mark at the same vertex wins.
    pub classes: Vec<(usize, Class)>,
    /// The spans per region side: 2 to 16 (1 to 16 for a linear cage).
    pub spans: usize,
    /// The cage's degree: 3, or 1.
    pub degree: usize,
}

/// One side of the filled sheet: a run of the loop and its tie.
#[derive(Clone, Debug, PartialEq)]
pub struct FillSide {
    /// The run's name on the cage: its lowest chart.
    pub chart: usize,
    /// That chart's side.
    pub side: Side,
    /// The loop vertex the run starts at (a corner, or a closed run's anchor), numbered as the
    /// opening's links are ([`FillRim::holes`]).
    pub from: usize,
    /// Its chain: record edges of its loop from the run's start vertex, in loop order.
    pub chain: Vec<(usize, bool)>,
    /// The tie's order: the highest of its edges'.
    pub order: usize,
    /// Its edges' orders where they differ (none where one order holds).
    pub orders: EdgeOrders,
    /// Its stops and kinks.
    pub layout: TieLayout,
    /// The pins on its edges.
    pub pins: Vec<(usize, usize)>,
}

/// A fill's layout, cage and start before the attachment (module notes, steps 1–6).
#[derive(Clone, Debug)]
pub struct FillStart {
    /// The body's record, which the ties name.
    pub record: Brep,
    /// The atlas plan, its layout with it.
    pub plan: FillPlan,
    /// The cage at pass 1's start.
    pub cage: TSpline,
    /// Pass 1's roles of the cage's points.
    pub roles: Vec<Role>,
    /// The sheet's sides, one per run.
    pub sides: Vec<FillSide>,
    /// The opening's links in `record`, the rim's first, then each hole's, each a record edge with
    /// whether the loop runs along it: loop vertex `k` (the layout's, [`FillSide::from`]) is the
    /// start of link `k`. The rim's own loops where no mark cut an edge; else their pieces on the
    /// cut copy, which `record` is.
    pub links: Vec<(usize, bool)>,
}

impl FillStart {
    /// The layout.
    #[must_use]
    pub fn layout(&self) -> &Layout {
        &self.plan.layout
    }
}

/// A filled sheet (module notes, step 7): the start, the cage the attachment was made on and the
/// attached sheet.
#[derive(Clone, Debug)]
pub struct Filled {
    /// The layout, pass 1's start and the ties.
    pub start: FillStart,
    /// The cage at the final start (pass 2's where an edge asks G1 or G2).
    pub cage: TSpline,
    /// The attached sheet.
    pub sheet: AttachedSheet,
}

/// The refusal of islands the layout has no valid grid round.
const PIECES_TOO_CLOSE: &str = "a fill can't lay its grid round the islands where they stand in this opening. Tip: move this feature before the islands in the timeline, so it fills the opening without them";

fn declined(words: String) -> Error {
    Error::Declined { kind: KIND, words }
}

/// The cage's or the layout's answer: a refusal of the user's rim or sizes (`Unsupported`,
/// `TooLarge`) declined in its words, a defect (`Invalid`: the input the layout or the cage was
/// given is malformed, which Fill's own checks exclude) an internal error.
fn cage_err(e: &SplineError) -> Error {
    match e {
        SplineError::Unsupported(m) | SplineError::TooLarge(m) => declined(m.clone()),
        SplineError::Invalid(m) => Error::Internal(format!("tspline_fill: {m}")),
    }
}

fn cancelled() -> Result<()> {
    if crate::cancel::is_cancelled() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

/// `(a + b) mod n` for `a, b < n`.
fn wrap(a: usize, b: usize, n: usize) -> usize {
    (a + b).checked_rem(n).unwrap_or(0)
}

/// One link of the loop: its record edge, its direction, its spline and its interval, and whether
/// the spline is a converted conic (its parameter then the record's only at its knots,
/// `chain::conic_angle`; as the attachment reads it, `tspline_attach::edge_curve`).
struct Link {
    edge: usize,
    along: bool,
    start: u32,
    curve: NurbsCurve,
    conic: bool,
    range: [f64; 2],
}

impl Link {
    /// The curve's parameter at the fraction `f` of the link, measured along the loop
    /// (`along_loop`) or against it: an affine map of its interval.
    fn param(&self, f: f64, along_loop: bool) -> f64 {
        interval_at(self.range, f, self.along == along_loop)
    }

    /// The record's parameter of the curve's point at the fraction `f` along the loop: the
    /// spline's own ([`Link::param`]), or a converted conic's angle there, as the attachment maps
    /// it. A cut on the record edge goes here, so it falls where the cage's place is.
    fn record_param(&self, f: f64) -> Result<f64> {
        self.record_at(self.param(f, true))
    }

    /// The record's parameter of the curve's point at its own parameter `s` (as
    /// [`Link::record_param`]).
    fn record_at(&self, s: f64) -> Result<f64> {
        if self.conic {
            let [t, _, _] = chain::conic_angle(&self.curve, s).map_err(status)?;
            Ok(t)
        } else {
            Ok(s)
        }
    }

    /// The side of the knots to read the curve at `t` from: from below at its end.
    fn span_at(&self, t: f64) -> Span {
        let [_, b] = self.range;
        if t >= b {
            Span::Left
        } else {
            Span::Right
        }
    }

    /// The point at the curve's parameter `t`.
    fn point(&self, t: f64) -> Result<Vec3> {
        let d = self.curve.derivs(t, self.span_at(t), 0).map_err(status)?;
        d.first().copied().ok_or(Error::Degenerate)
    }

    /// The derivative along the loop at the fraction `f` of the link along it.
    fn tangent(&self, f: f64) -> Result<Vec3> {
        self.tangent_at(self.param(f, true))
    }

    /// The derivative along the loop at the curve's parameter `t`.
    fn tangent_at(&self, t: f64) -> Result<Vec3> {
        let d = self.curve.derivs(t, self.span_at(t), 1).map_err(status)?;
        let v = d.get(1).copied().ok_or(Error::Degenerate)?;
        Ok(along_loop(v, self.along))
    }
}

/// The loop as links (module notes, step 1).
fn read_loop(record: &Brep, chain: &[(usize, bool)]) -> Result<Vec<Link>> {
    if chain.is_empty() {
        return Err(Error::Argument);
    }
    let mut links = Vec::new();
    let mut ends = Vec::new();
    for &(e, along) in chain {
        let edge = record.edges.get(e).ok_or(Error::Argument)?;
        let [v0, v1] = edge.vertices;
        ends.push(if along { (v0, v1) } else { (v1, v0) });
        links.push(one_link(record, (e, along))?);
    }
    let k = ends.len();
    for i in 0..k {
        let next = wrap(i, 1, k);
        if ends.get(i).map(|x| x.1) != ends.get(next).map(|x| x.0) {
            return Err(declined(format!(
                "the picked edges do not close one loop: edge {i} of the loop does not end where edge {next} starts"
            )));
        }
    }
    Ok(links)
}

/// Record edge `e` walked along it or not, as a link.
fn one_link(record: &Brep, (e, along): (usize, bool)) -> Result<Link> {
    let edge = record.edges.get(e).ok_or(Error::Argument)?;
    let [v0, v1] = edge.vertices;
    let (curve, conic) = edge_curve(record, edge).map_err(|e| match e {
        Error::Unsupported(_) => declined(
            "a rim edge lies on a traced intersection curve, which has no exact form to fill to: pick edges with an exact curve".into(),
        ),
        other => other,
    })?;
    let (a, b) = curve.param_bounds();
    Ok(Link {
        edge: e,
        along,
        start: if along { v0 } else { v1 },
        curve,
        conic,
        range: [a, b],
    })
}

/// The record vertex a link starts at, for refusals.
fn vertex_point(record: &Brep, link: &Link) -> [f64; 3] {
    usize::try_from(link.start)
        .ok()
        .and_then(|v| record.vertices.get(v))
        .map_or([f64::NAN; 3], |v| v.point)
}

/// The record point a loop's link, record edge `e` walked along it or not, starts at, for refusals.
fn vertex_of_link(record: &Brep, e: usize, along: bool) -> [f64; 3] {
    record
        .edges
        .get(e)
        .and_then(|edge| {
            let [v0, v1] = edge.vertices;
            let v = if along { v0 } else { v1 };
            record.vertices.get(v as usize)
        })
        .map_or([f64::NAN; 3], |v| v.point)
}

/// The face both rim edges `before` and `after` bound, where they bound one (the lowest such, or
/// `prefer` where they both bound it: Replace's face), with its partial derivatives at their shared
/// vertex (`after`'s start along the loop), read on `after`'s pcurve there: what the vertex's turn
/// is measured on (module notes, step 2; the kernel's `rim_turn_on_face`). `None` where the two
/// bound no face together (or not `prefer`, when given).
fn on_face(
    record: &Brep,
    before: &Link,
    after: &Link,
    prefer: Option<u32>,
) -> Result<Option<(Vec3, Vec3)>> {
    let faces_of = |e: usize| -> BTreeSet<u32> {
        record
            .edges
            .get(e)
            .map(|x| x.uses.iter().map(|u| u.face).collect())
            .unwrap_or_default()
    };
    let common: BTreeSet<u32> = faces_of(before.edge)
        .intersection(&faces_of(after.edge))
        .copied()
        .collect();
    let found = match prefer {
        Some(p) => common.contains(&p).then_some(p),
        None => common.first().copied(),
    };
    let Some(f) = found else {
        return Ok(None);
    };
    partials_on(record, f, after, start_param(after)).map(Some)
}

/// A fan of faces round a rim's vertex ([`fan_at`]): each face's corner there, and the normals of the
/// first and the last, turned so the opening is on the rim's left.
struct Fan {
    corners: Vec<FaceCorner>,
    normals: [Vec3; 2],
}

/// The faces round the vertex between the rim's links `before` and `after`, from the one's face over
/// the edges they share to the other's (module notes, step 2). `None` where they are not one fan: a
/// rim edge with more faces than one, an edge between them with other than two, a face that comes to
/// the vertex twice, a closed edge there, or a face with no normal at it.
fn fan_at(record: &Brep, before: &Link, after: &Link) -> Result<Option<Fan>> {
    let faces_of = |e: usize| -> Vec<u32> {
        record
            .edges
            .get(e)
            .map(|x| x.uses.iter().map(|u| u.face).collect())
            .unwrap_or_default()
    };
    let (&[first], &[last]) = (
        faces_of(before.edge).as_slice(),
        faces_of(after.edge).as_slice(),
    ) else {
        return Ok(None);
    };
    let at = after.start;
    let (mut f, mut from) = (first, before.edge);
    let mut corners: Vec<FaceCorner> = Vec::new();
    let mut seen = BTreeSet::new();
    let mut ends: [Option<Vec3>; 2] = [None, None];
    loop {
        cancelled()?;
        if !seen.insert(f) {
            return Ok(None);
        }
        let Some((into, out)) = corner_uses(record, f, at) else {
            return Ok(None);
        };
        let to = if into.0 == from {
            out.0
        } else if out.0 == from {
            into.0
        } else {
            return Ok(None);
        };
        // an edge with no exact form tells no tangent here
        let (Ok(l_in), Ok(l_out)) = (one_link(record, into), one_link(record, out)) else {
            return Ok(None);
        };
        let (su, sv) = partials_on(record, f, &l_out, start_param(&l_out))?;
        let Some(normal) = natural_normal(su, sv) else {
            return Ok(None);
        };
        corners.push(FaceCorner {
            t_in: l_in.tangent(1.0)?,
            t_out: l_out.tangent(0.0)?,
            normal,
        });
        // the opening lies across the rim's edge from the face: on the rim's left about the face's
        // normal where the face's loop runs against the rim there, else about its opposite
        for (rim, end) in [(before, 0), (after, 1)] {
            let used = [into, out].into_iter().find(|u| u.0 == rim.edge);
            if let (Some((_, forward)), Some(slot)) = (used, ends.get_mut(end)) {
                *slot = Some(if forward == rim.along {
                    -normal
                } else {
                    normal
                });
            }
        }
        if to == after.edge {
            break;
        }
        let next: Vec<u32> = faces_of(to);
        let &[a, b] = next.as_slice() else {
            return Ok(None);
        };
        f = if a == f { b } else { a };
        from = to;
    }
    Ok(match ends {
        [Some(a), Some(b)] if f == last => Some(Fan {
            corners,
            normals: [a, b],
        }),
        _ => None,
    })
}

/// The two uses face `f`'s loops have at vertex `at`, the one coming in and the one going out, each
/// its edge and whether the loop runs along it; `None` where `f` comes to `at` other than once.
fn corner_uses(record: &Brep, f: u32, at: u32) -> Option<((usize, bool), (usize, bool))> {
    let mut found = None;
    for l in &record.faces.get(f as usize)?.loops {
        let Loop::Edges { edges } = l else { continue };
        for (i, u) in edges.iter().enumerate() {
            let next = edges.get(wrap(i, 1, edges.len()))?;
            let [v0, v1] = record.edges.get(u.edge as usize)?.vertices;
            if (if u.forward { v1 } else { v0 }) != at {
                continue;
            }
            if found.is_some() || edges.len() < 2 {
                return None;
            }
            found = Some((
                (u.edge as usize, u.forward),
                (next.edge as usize, next.forward),
            ));
        }
    }
    found
}

/// The record's parameter where link `l` starts along the loop: an end of its interval.
fn start_param(l: &Link) -> f64 {
    let [a, b] = l.range;
    if l.along {
        a
    } else {
        b
    }
}

/// The record's parameter of the place `at` (a fraction along the loop) on link `l`: its start
/// exactly at 0 ([`start_param`]), else [`Link::record_param`].
fn place_param(l: &Link, at: f64) -> Result<f64> {
    if at == 0.0 {
        Ok(start_param(l))
    } else {
        l.record_param(at)
    }
}

/// Face `f`'s parameters at link `l`'s record parameter `t`, read on the pcurve of `l`'s edge's
/// use on `f` (Replace's face, whose loops' edges it uses once each).
fn uv_on(record: &Brep, f: u32, l: &Link, t: f64) -> Result<[f64; 2]> {
    let edge = record.edges.get(l.edge).ok_or(Error::Argument)?;
    let used = edge
        .uses
        .iter()
        .find(|u| u.face == f)
        .ok_or(Error::Argument)?;
    let face = record.faces.get(f as usize).ok_or(Error::Argument)?;
    let oriented = face
        .loops
        .get(used.r#loop as usize)
        .and_then(|l| match l {
            Loop::Edges { edges } => edges.get(used.position as usize),
            Loop::Vertex { .. } => None,
        })
        .ok_or(Error::Argument)?;
    pcurve::eval(&oriented.pcurve, t).ok_or(Error::Degenerate)
}

/// Face `f`'s partial derivatives at link `l`'s record parameter `t` ([`uv_on`]).
fn partials_on(record: &Brep, f: u32, l: &Link, t: f64) -> Result<(Vec3, Vec3)> {
    let [u, v] = uv_on(record, f, l, t)?;
    let face = record.faces.get(f as usize).ok_or(Error::Argument)?;
    let surface = ExactSurface::new(face.parameters()).map_err(|e| Error::Record(e.to_string()))?;
    let (_, su, sv) = surface.derivs(u, v).ok_or(Error::Degenerate)?;
    Ok((su.into(), sv.into()))
}

/// Replace's refusal of a face whose parameters collapse at `at`: a cone's tip,
/// or a pole of its parameters.
fn pole_at(record: &Brep, f: u32, at: [f64; 3]) -> Error {
    let cone = record
        .faces
        .get(f as usize)
        .is_some_and(|x| matches!(x.surface, Surface::Cone { .. }));
    if cone {
        declined(format!(
            "the face holds the cone's tip at {at:?}: no smooth surface replaces it there: keep the tip, or replace a face of the cone that stays clear of it"
        ))
    } else {
        declined(format!(
            "the face's own parameters collapse at its pole at {at:?} (a sphere's or a dome's pole, or a side of its surface drawn to a point), where Replace cannot map the new surface onto it: replace a face that stays clear of the pole"
        ))
    }
}

/// The layout, atlas, start and ties of a rim (module notes, steps 0–6).
///
/// # Errors
/// [`Error::Argument`] for no edge, an index past its list, an order above G2, a degree other than
/// 3 or 1, spans outside 2 (1 for a linear cage) to `atlas_layout::MAX_SPANS`, a mark on an edge
/// past the body's or at a point that is not finite; declined, naming it: a mark on no edge of the
/// opening, two marks on one point of the rim (naming both), edges that do not close one loop, a
/// traced intersection edge, a cusp, a slit or a fold (naming the vertex), a turn of the grid no
/// split point lands on (naming the vertex: module notes, step 3), a rim with one corner, a size past the
/// cage's limits (naming it), a cage
/// the attach rule would change at G0, a layout the rim's lengths cannot take (naming the loop's
/// vertices); with holes, loops that are no rim with its holes (as [`rim_loops`] declines them)
/// or no longer lie as picked; [`Error::Internal`] for a defect the layout or the cage reports;
/// the kernel's.
pub fn fill_start(rim: &FillRim<'_>) -> Result<FillStart> {
    let marked = marks::marked(rim)?;
    start_of(&marked.rim(rim), None)
}

/// [`fill_start`] on a rim whose marks are cut in (no mark left), laid out for the cage `given`
/// where there is one ([`laid_out_on`]).
fn start_of(rim: &FillRim<'_>, given: Option<&TSpline>) -> Result<FillStart> {
    let laid = laid_out(rim, given)?;
    let (cage, roles) = pass_one(&laid.cage, &laid, flat_fill(&laid.sides))?;
    let links = laid.links.iter().map(|l| (l.edge, l.along)).collect();
    Ok(FillStart {
        record: laid.record,
        plan: laid.plan,
        cage,
        roles,
        sides: laid.sides,
        links,
    })
}

/// The start on `cage`, a cage of the rim's layout as the user has edited it (the
/// rebase): the same charts and sides, its T-mesh as a split, a split in two, a merge or the attach
/// rule's refinement or closure left it. The start is solved on that T-mesh and atlas from the
/// rim, as [`fill_start`] solves it on the layout's own cage, with pass 2 where an edge asks G1 or
/// G2 (as [`filled_sheet`]): the start the app's offsets are measured from (offset = absolute −
/// start), one point per point of `cage`, with the points' roles. Only `cage`'s T-mesh is read,
/// never where its points are ([`FillPlan::seat`]): the start holds some points where they come (a
/// hidden frame point at a corner, which no side claims), and taken from a shaped cage those would
/// carry a move beside a corner into the start, so every free point would shift at the next build,
/// and further at each edit. Deterministic.
///
/// # Errors
/// [`fill_start`]'s, the start's size checks among them; [`Error::Refused`] for a cage that is not
/// of the rim's layout (another degree, other charts, a side of the layout that is no side of the
/// cage or runs through other parts) or that its sides' attach rule would still refine (apply the
/// rule first, as the attachment does); `attached_sheet_ordered`'s for pass 2.
pub fn fill_start_on(rim: &FillRim<'_>, cage: &TSpline) -> Result<(TSpline, Vec<Role>)> {
    let marked = marks::marked(rim)?;
    let laid = laid_out(&marked.rim(rim), Some(cage))?;
    same_atlas(&laid.cage, &laid.sides, cage)?;
    let (ruled, _) = rule_of(cage, &laid.sides).map_err(|e| cage_err(&e))?;
    if ruled != *cage {
        return Err(Error::Refused {
            operation: ON_CAGE,
            reason: "a cage its sides' attach rule would still refine: apply the rule to it first",
        });
    }
    let (start, roles) = pass_one(&seated(&laid, cage)?, &laid, flat_fill(&laid.sides))?;
    if flat_fill(&laid.sides) {
        return Ok((start, roles));
    }
    let (solved, roles, _) =
        start_pass_two((&start, &roles), &laid.record, &laid.sides, laid.tolerance)?;
    if solved.points().len() != cage.points().len() {
        return Err(Error::Internal(
            "tspline_fill: the attachment refined a cage its rule had closed".into(),
        ));
    }
    Ok((solved, roles))
}

/// `cage`, a cage of the rim's layout as an edit left it (its T-mesh split or merged, or the rim's
/// orders changed since), closed under its sides' attach rule at the rim's orders,
/// as the attachment closes it: what [`fill_start_on`] takes. The surface is kept, but as
/// the report says (the closure's lines, a star point's rings split).
///
/// # Errors
/// [`fill_start`]'s layout errors; [`Error::Refused`] for a cage not of the rim's layout; the
/// rule's.
pub fn fill_ruled_on(rim: &FillRim<'_>, cage: &TSpline) -> Result<(TSpline, SplitReport)> {
    let marked = marks::marked(rim)?;
    let laid = laid_out(&marked.rim(rim), Some(cage))?;
    ruled_on(&laid, cage)
}

/// `cage`, of `laid`'s layout, closed under its sides' rule.
fn ruled_on(laid: &Laid, cage: &TSpline) -> Result<(TSpline, SplitReport)> {
    same_atlas(&laid.cage, &laid.sides, cage)?;
    rule_of(cage, &laid.sides).map_err(|e| cage_err(&e))
}

/// `cage`, of `laid`'s layout, with its points placed as the layout places its own cage's.
fn seated(laid: &Laid, cage: &TSpline) -> Result<TSpline> {
    laid.plan.seat(cage, &laid.places).map_err(|e| cage_err(&e))
}

/// The spans a layout's cage was laid out with: its first chart's domain `[0, n]`, `n` unit
/// squares (`atlas_layout`), which no split, merge or rule changes. `None` for a cage no layout
/// makes.
fn laid_spans(cage: &TSpline) -> Option<usize> {
    let [[a, b], _] = cage.chart_domain(0)?;
    (a == 0.0)
        .then(|| (1..=MAX_SPANS).find(|&n| b == n as f64))
        .flatten()
}

/// The operation's name in refusals of a given cage.
const ON_CAGE: &str = "tspline_fill: a given cage";

/// Whether `cage` is of the rim's layout (`plan`, the layout's own cage, and its sides): the same
/// degree and charts, and each of the layout's sides a side of `cage` named the same and running
/// through as many chart sides. Its T-mesh may differ (splits, merges, the attach rule's lines).
fn same_atlas(plan: &TSpline, sides: &[FillSide], cage: &TSpline) -> Result<()> {
    let refused = |reason: &'static str| {
        Err(Error::Refused {
            operation: ON_CAGE,
            reason,
        })
    };
    if cage.degree() != plan.degree() {
        return refused("a cage of another degree than the rim's layout's");
    }
    if cage.chart_count() != plan.chart_count() {
        return refused("a cage whose charts are not the rim's layout's");
    }
    // the ties' stops are places on the grid the layout made
    if laid_spans(cage) != laid_spans(plan) {
        return refused("a cage laid out with other spans than the rim's layout now needs");
    }
    for s in sides {
        let ours = plan.sheet_run(s.chart, s.side).map_err(|e| cage_err(&e))?;
        match cage.sheet_run(s.chart, s.side) {
            Ok(run)
                if run.chart == s.chart
                    && run.side == s.side
                    && run.parts.len() == ours.parts.len()
                    && run.closed == ours.closed => {}
            _ => return refused("a cage whose sides are not the rim's layout's"),
        }
    }
    Ok(())
}

/// The ties for `attached_sheet_ordered` of `sides` on `record`, one per side, each named by its
/// chart.
fn ties_of<'a>(record: &'a Brep, sides: &[FillSide]) -> Vec<(usize, Tied<'a>)> {
    sides
        .iter()
        .map(|s| {
            (
                s.chart,
                Tied::Edges(Tie {
                    side: s.side,
                    order: s.order,
                    target: record,
                    chain: s.chain.clone(),
                    pins: s.pins.clone(),
                }),
            )
        })
        .collect()
}

/// The attach rule `cage` keeps for `sides` as the attachment makes it: at their orders.
fn rule_of(
    cage: &TSpline,
    sides: &[FillSide],
) -> std::result::Result<(TSpline, SplitReport), SplineError> {
    let ordered: Vec<(usize, Side, usize)> =
        sides.iter().map(|s| (s.chart, s.side, s.order)).collect();
    cage.attach_rule_report(&ordered)
}

/// A rim laid out (module notes, steps 1–5): the record, the plan, the plan's cage (before its
/// start), the sides, the opening's links with each loop's `[first, end)` of them, and the kinks'
/// columns with their bisectors.
struct Laid {
    record: Brep,
    plan: FillPlan,
    /// The loop's points the plan's cage is placed by.
    places: Vec<PlainVec3>,
    cage: TSpline,
    sides: Vec<FillSide>,
    links: Vec<Link>,
    bounds: Vec<[usize; 2]>,
    kinks: Vec<KinkColumn>,
    /// Each kink's bisector as the kernel gave it, in `kinks`' order (Replace maps it into its
    /// face's parameters for ψ).
    bisectors: Vec<Vec3>,
    /// The body's tolerance.
    tolerance: f64,
}

/// The `[first, end)` of the opening's links of the loop link `k` is on.
fn loop_bounds(bounds: &[[usize; 2]], k: usize) -> [usize; 2] {
    bounds
        .iter()
        .copied()
        .find(|&[a, z]| a <= k && k < z)
        .unwrap_or([0, 0])
}

/// Link `k` moved `i` links on round its loop.
fn step(bounds: &[[usize; 2]], k: usize, i: usize) -> usize {
    let [a, z] = loop_bounds(bounds, k);
    a + (k.saturating_sub(a) + i)
        .checked_rem(z.saturating_sub(a))
        .unwrap_or(0)
}

/// How many links on round their loop link `to` is from link `from` (0 at `from` itself).
fn steps(bounds: &[[usize; 2]], from: usize, to: usize) -> usize {
    let [a, z] = loop_bounds(bounds, from);
    let size = z.saturating_sub(a);
    (to + size)
        .saturating_sub(from)
        .checked_rem(size)
        .unwrap_or(0)
}

/// The link before link `k` round its loop.
fn back(bounds: &[[usize; 2]], k: usize) -> usize {
    let [a, z] = loop_bounds(bounds, k);
    step(bounds, k, z.saturating_sub(a).saturating_sub(1))
}

/// Fill's refusal of picked loops that are no rim with its holes, each loop
/// named by a point of it (`at`, by its place in the pick); `None` for a rim with its holes.
fn not_one_opening(nesting: &Nesting, at: &dyn Fn(usize) -> [f64; 3]) -> Option<Error> {
    match *nesting {
        Nesting::Holes { .. } => None,
        Nesting::Apart { outer, apart } => Some(declined(format!(
            "the picked edges make separate openings: the loop through {:?} lies outside the loop through {:?}: Fill fills one opening at a time, with the holes inside it: fill each on its own",
            at(apart),
            at(outer)
        ))),
        Nesting::Nested { hole, inner } => Some(declined(format!(
            "the loop through {:?} lies inside the hole through {:?}: Fill fills an opening with holes, not a hole within a hole: fill the inner loop's opening on its own",
            at(inner),
            at(hole)
        ))),
        Nesting::Deep { outer, apart } => Some(declined(format!(
            "the loop through {:?} lies farther from the loop through {:?} along the opening's direction than that loop is wide, so they are not one shallow opening: fill each on its own",
            at(apart),
            at(outer)
        ))),
        Nesting::TooComplex { a, b } => Some(declined(format!(
            "the loops through {:?} and {:?} have too many curve pieces to decide how they lie: fill each on its own, or pick simpler loops",
            at(a),
            at(b)
        ))),
        Nesting::Undecided { a, b } => Some(declined(format!(
            "Fill cannot tell how the loops through {:?} and {:?} lie: seen square to the opening, their outlines meet, overlap or come within rounding of each other, so they are neither surely a rim and its hole nor surely separate openings: fill each loop on its own, or pick loops that lie clear of each other",
            at(a),
            at(b)
        ))),
    }
}

/// Steps 1–5 of [`fill_start`] (module notes).
fn laid_out(rim: &FillRim<'_>, given: Option<&TSpline>) -> Result<Laid> {
    laid_out_on(rim, None, given)
}

/// [`laid_out`], or with `face` given, Replace's: the loops are that face's
/// own, as its record gives them (its outer loop the rim, its inner loops the holes), so the
/// nesting is not asked; each vertex's turn is measured in the face's tangent plane about its
/// natural normal (the kernel's `face_chart::natural_normal`, which the face's loops run round:
/// the old face's own corner angle), and each kink's bisector lies in that plane about it. A place
/// where the face's parameters do not chart its tangent plane (a pole) is refused, naming it.
///
/// With `given`, a cage already laid out for this rim, the layout is made at that cage's spans
/// (module notes, step 4).
#[allow(clippy::too_many_lines)]
fn laid_out_on(rim: &FillRim<'_>, face: Option<u32>, given: Option<&TSpline>) -> Result<Laid> {
    cancelled()?;
    if !rim.marks.is_empty() {
        return Err(Error::Internal(
            "tspline_fill: a rim laid out before its marks were cut in".into(),
        ));
    }
    let least_spans = if rim.degree == 1 { 1 } else { 2 };
    if !matches!(rim.degree, 1 | 3) || !(least_spans..=MAX_SPANS).contains(&rim.spans) {
        return Err(Error::Argument);
    }
    if rim.holes.len() > MAX_HOLES {
        return Err(declined(format!(
            "the opening has {} holes, more than Fill lays out ({MAX_HOLES}): fill it in parts",
            rim.holes.len()
        )));
    }
    let loops: Vec<&[(usize, bool)]> = std::iter::once(rim.chain.as_slice())
        .chain(rim.holes.iter().map(Vec::as_slice))
        .collect();
    let count = rim.chain.len() + rim.holes.iter().map(Vec::len).sum::<usize>();
    if rim.order > 2 || rim.orders.iter().any(|&(i, o)| o > 2 || i >= count) {
        return Err(Error::Argument);
    }
    let mut order_of = vec![rim.order; count];
    for &(i, o) in &rim.orders {
        if let Some(slot) = order_of.get_mut(i) {
            *slot = o;
        }
    }
    let (record, rorder) = rim.body.to_record()?;
    let mut links = Vec::new();
    let mut bounds: Vec<[usize; 2]> = Vec::new();
    for l in &loops {
        let first = links.len();
        links.extend(read_loop(&record, l)?);
        bounds.push([first, links.len()]);
    }
    let n = links.len();
    if n > MAX_LOOP_VERTICES {
        return Err(declined(format!(
            "the rim has {n} edges, more than Fill lays out ({MAX_LOOP_VERTICES}): fill it in parts"
        )));
    }
    let rim_links = bounds.first().map_or(0, |b| b[1]);
    // 2. lengths, tangents, the vector area and each vertex's turn
    let mut lengths = Vec::new();
    let mut t_start = Vec::new();
    let mut t_end = Vec::new();
    for l in &links {
        let [a, b] = l.range;
        lengths.push(
            l.curve
                .arc_length(a, b, chain::ARC_TOL, ToleranceKind::Relative)
                .map_err(status)?,
        );
        t_start.push(l.tangent(0.0)?);
        t_end.push(l.tangent(1.0)?);
    }
    let per_loop: Vec<Vec<(&NurbsCurve, bool)>> = bounds
        .iter()
        .map(|&[a, z]| {
            links
                .get(a..z)
                .unwrap_or_default()
                .iter()
                .map(|l| (&l.curve, l.along))
                .collect()
        })
        .collect();
    let area =
        loop_area(per_loop.first().map(Vec::as_slice).unwrap_or_default()).map_err(status)?;
    // the holes lie in the rim, the rim first and each hole the other way round
    // each loop's first vertex, which refusals name it by
    let at = |l: usize| {
        bounds
            .get(l)
            .and_then(|&[a, _]| links.get(a))
            .map_or([f64::NAN; 3], |x| vertex_point(&record, x))
    };
    if !rim.holes.is_empty() && face.is_none() {
        let nesting = loop_nesting(&per_loop, crate::cancel::current().as_ref()).map_err(status)?;
        if let Some(refused) = not_one_opening(&nesting, &at) {
            return Err(refused);
        }
        if !matches!(&nesting, Nesting::Holes { outer: 0, reversed } if reversed.iter().all(|r| !r))
        {
            return Err(declined(
                "the opening's loops no longer lie as they were picked (the rim is not the outer loop, or a hole runs round the rim's way): fill the opening again".into(),
            ));
        }
    }
    let tangents = |k: usize| -> Option<(Vec3, Vec3)> {
        let before = back(&bounds, k);
        Some((*t_end.get(before)?, *t_start.get(k)?))
    };
    let mut vertices = Vec::new();
    // each vertex where the rim passes over edges of the body, with the opening's bisector there
    let mut folds: Vec<(usize, Vec3)> = Vec::new();
    for (k, l) in links.iter().enumerate() {
        cancelled()?;
        let (t_in, t_out) = tangents(k).ok_or(Error::Argument)?;
        let before = links.get(back(&bounds, k)).ok_or(Error::Argument)?;
        let hole = k >= rim_links;
        let at = vertex_point(&record, l);
        let turn = match (face, on_face(&record, before, l, face)?) {
            (Some(f), Some((su, sv))) => {
                let n = natural_normal(su, sv).ok_or_else(|| pole_at(&record, f, at))?;
                rim_turn_on_face(t_in, t_out, su, sv, n, CORNER_BAND_DEG)
            }
            (Some(_), None) => {
                return Err(Error::Internal(
                    "tspline_replace: two edges of the face's loop that do not both bound the face"
                        .into(),
                ))
            }
            (None, Some((su, sv))) => rim_turn_on_face(t_in, t_out, su, sv, area, CORNER_BAND_DEG),
            (None, None) => rim_turn(t_in, t_out, area, CORNER_BAND_DEG),
        }
        .map_err(status)?;
        let turn = match (turn, face) {
            (RimTurn::Fold { .. }, None) => match fan_at(&record, before, l)? {
                Some(fan) => {
                    let read = unfolded_turn(t_in, t_out, &fan.corners, CORNER_BAND_DEG)
                        .map_err(status)?;
                    match (read, fold_bisector(t_in, t_out, fan.normals)) {
                        (Some(read), Some(b)) => {
                            folds.push((k, b));
                            read
                        }
                        _ => turn,
                    }
                }
                None => turn,
            },
            _ => turn,
        };
        let given = rim.classes.iter().find(|c| c.0 == k).map(|c| c.1);
        let (class, theta) = match (turn, given) {
            (RimTurn::Pinched { reflex, .. }, _) => {
                return Err(declined(format!(
                    "the rim turns straight back at {at:?}: its two edges meet within 0.5° of parallel ({}), which no surface fills: {}",
                    if reflex { "a slit" } else { "a cusp" },
                    if reflex {
                        "widen the slit so its sides meet at an angle"
                    } else {
                        "round or cut off the sharp point so its edges meet at an angle"
                    }
                )))
            }
            (RimTurn::Slit { theta }, _) => {
                return Err(declined(format!(
                    "the rim turns back at {at:?} by {theta:.2}°, so the two regions there would meet flat: a slit, which no surface fills: open the notch wider"
                )))
            }
            (RimTurn::Fold { .. }, _) => {
                return Err(declined(format!(
                    "at {at:?} the rim passes from one face of the body to another across an edge of the body, and the faces there do not tell Fill how it turns: fill the opening on a sheet of those faces (copy them with Offset Surface at 0), split the rim's edges so a corner of the opening lies on one face, or fill the opening in two parts"
                )))
            }
            (RimTurn::Corner { theta }, g) => (g.unwrap_or(Class::Corner), theta),
            // a hole's corner may be the island's: the opening turns reflex there
            // a corner given where the opening does not turn is a turn of the grid
            (RimTurn::Straight { theta }, Some(Class::Corner)) if theta >= 180.0 => {
                (Class::Turn, theta)
            }
            (RimTurn::Straight { theta }, g) => (
                g.unwrap_or_else(|| {
                    if hole && hole_corner(theta, CORNER_BAND_DEG) {
                        Class::Corner
                    } else {
                        Class::Straight
                    }
                }),
                theta,
            ),
        };
        vertices.push(LoopVertex {
            class,
            turn: theta,
            length: lengths.get(k).copied().ok_or(Error::Argument)?,
        });
    }
    let per_loop_vertices: Vec<Vec<LoopVertex>> = bounds
        .iter()
        .map(|&[a, z]| vertices.get(a..z).unwrap_or_default().to_vec())
        .collect();
    // the seams' ends: the ring's start pair, or the seams O–H1, …, Hh–O
    let seams: Vec<Seam> = if rim.holes.is_empty() {
        Vec::new()
    } else {
        let points: Vec<Vec<Vec3>> = bounds
            .iter()
            .map(|&[a, z]| {
                links
                    .get(a..z)
                    .unwrap_or_default()
                    .iter()
                    .map(|l| {
                        let [x, y, w] = vertex_point(&record, l);
                        Vec3::new(x, y, w)
                    })
                    .collect()
            })
            .collect();
        match opening_seams(&points, &per_loop, crate::cancel::current().as_ref())
            .map_err(status)?
        {
            SeamPick::Ends(e) => e
                .into_iter()
                .map(|s| Seam {
                    loops: s.loops,
                    ends: s.ends,
                })
                .collect(),
            SeamPick::Crosses { seam, other } => {
                return Err(declined(format!(
                    "the seam Fill would lay between the loops through {:?} and {:?} would cross the loop through {:?}: fill the opening in parts, or pick the holes in another way",
                    at(seam[0]),
                    at(seam[1]),
                    at(other)
                )))
            }
            SeamPick::TooComplex { seam, other } => {
                return Err(declined(format!(
                    "too many curve pieces to decide whether the seam between the loops through {:?} and {:?} clears the loop through {:?}: fill the opening in parts",
                    at(seam[0]),
                    at(seam[1]),
                    at(other)
                )))
            }
        }
    };
    // 3. the layout, asking where a cut falls
    let body = rim.body;
    let mut lands = |pos: LoopPos| -> std::result::Result<Lands, SplineError> {
        let l = links
            .get(pos.edge)
            .ok_or_else(|| SplineError::Invalid("a place on no edge of the loop".into()))?;
        let t = l
            .record_param(pos.at)
            .map_err(|e| SplineError::Invalid(format!("a place on the rim: {e}")))?;
        let landed = edge_cut_lands(body, &rorder, l.edge, t)
            .map_err(|e| SplineError::Invalid(format!("where a cut falls on the rim: {e}")))?;
        Ok(match (landed, l.along) {
            (CutLands::Inside, _) => Lands::Inside,
            (CutLands::AtStart(_), true) | (CutLands::AtEnd(_), false) => Lands::AtStart,
            (CutLands::AtEnd(_), true) | (CutLands::AtStart(_), false) => Lands::AtEnd,
        })
    };
    let layout = opening_layout(&per_loop_vertices, &seams, LARGEST_FAN, &mut lands).map_err(
        |e| match &e {
            // the layout names loop vertices by number: list them with their points
            SplineError::Unsupported(m) => {
                let listed: Vec<String> = links
                    .iter()
                    .enumerate()
                    .map(|(k, l)| format!("{k} at {:?}", vertex_point(&record, l)))
                    .collect();
                declined(format!(
                    "{m} (the opening's vertices in loop order, the rim's first: {})",
                    listed.join(", ")
                ))
            }
            _ => cage_err(&e),
        },
    )?;
    // a corner where the opening does not turn would be flat or folded (module notes, step 2)
    if layout
        .corners
        .iter()
        .any(|&k| layout.vertices.get(k).is_some_and(|v| v.turn >= 180.0))
    {
        return Err(Error::Internal(
            "tspline_fill: a layout corner where the opening does not turn".into(),
        ));
    }
    if layout.family == Family::CornerRing {
        let at = layout
            .corners
            .first()
            .and_then(|&k| links.get(k))
            .map_or([f64::NAN; 3], |l| vertex_point(&record, l));
        return Err(declined(format!(
            "the rim has one corner, at {at:?}: such a rim fills as a ring of regions that turn round its middle, which is not yet built: add a split point on the rim, or make a second corner"
        )));
    }
    cancelled()?;
    // 4. the atlas
    // a Tangent fill's grid beside its star points (module notes, step 4)
    let tangent = order_of.contains(&1);
    let stars = layout.inner.iter().any(|&v| v != 4);
    let spans = match given.and_then(laid_spans) {
        Some(n) => n,
        None if tangent && stars => rim.spans.max(TANGENT_STAR_SPANS),
        None => rim.spans,
    };
    let plan = fill_plan(layout, spans, rim.degree).map_err(|e| cage_err(&e))?;
    let mut place = |pos: LoopPos| -> std::result::Result<PlainVec3, SplineError> {
        let l = links
            .get(pos.edge)
            .ok_or_else(|| SplineError::Invalid("a place on no edge of the loop".into()))?;
        let p = l
            .point(l.param(pos.at, true))
            .map_err(|e| SplineError::Invalid(format!("a place on the rim: {e}")))?;
        Ok(p.into())
    };
    let (mut plan, places) = plan.seated(&mut place).map_err(|e| cage_err(&e))?;
    // Replace's start is fitted to the face it replaces, not solved from these speeds
    if face.is_none() {
        let order = |k: usize| order_of.get(k).copied().unwrap_or(rim.order);
        let tolerance = body.tolerance()?;
        slow_to_the_room(
            &mut plan, &record, &links, &bounds, &rim.pins, &order, tolerance,
        )?;
    }
    let cage = plan
        .cage(&places)
        .map_err(|e| match (&e, plan.layout.family) {
            // Cut round several islands, regions can close a ring too short for the cage's functions,
            // at any spans: the layout's limit, not a defect.
            (SplineError::Invalid(_), Family::Pieces(_)) => declined(PIECES_TOO_CLOSE.into()),
            _ => cage_err(&e),
        })?;
    // 5. the ties
    let bisector_at = |pos: LoopPos| -> Result<Vec3> {
        if let (0.0, Some(&(_, b))) = (pos.at, folds.iter().find(|x| x.0 == pos.edge)) {
            return Ok(b);
        }
        let l = links.get(pos.edge).ok_or(Error::Argument)?;
        let (t_in, t_out) = if pos.at == 0.0 {
            tangents(pos.edge).ok_or(Error::Argument)?
        } else {
            let t = l.tangent(pos.at)?;
            (t, t)
        };
        // Replace's: about the face's normal there, so the bisector lies in its tangent plane
        let about = match face {
            Some(f) => {
                let (su, sv) = partials_on(&record, f, l, place_param(l, pos.at)?)?;
                natural_normal(su, sv).ok_or_else(|| {
                    let p = l
                        .point(l.param(pos.at, true))
                        .map_or([f64::NAN; 3], |p| [p.x, p.y, p.z]);
                    pole_at(&record, f, p)
                })?
            }
            None => area,
        };
        kink_bisector(t_in, t_out, about).map_err(status)
    };
    let mut sides = Vec::new();
    for (ri, run) in plan.runs.iter().enumerate() {
        let count = if run.from == run.to {
            let [a, z] = loop_bounds(&bounds, run.from);
            z.saturating_sub(a)
        } else {
            steps(&bounds, run.from, run.to)
        };
        let link_at = |i: usize| step(&bounds, run.from, i);
        let index_of = |v: usize| steps(&bounds, run.from, v);
        let chain_list: Vec<(usize, bool)> = (0..count)
            .filter_map(|i| links.get(link_at(i)).map(|l| (l.edge, l.along)))
            .collect();
        let stops = run.stops.iter().map(|&(v, s)| (index_of(v), s)).collect();
        let mut bisect = Vec::new();
        for k in plan.kinks.iter().filter(|k| k.run == ri) {
            if let Some(v) = k.vertex {
                let b = bisector_at(LoopPos { edge: v, at: 0.0 })?;
                bisect.push((index_of(v), [b.x, b.y, b.z]));
            }
        }

        let orders: Vec<usize> = (0..count)
            .map(|i| order_of.get(link_at(i)).copied().unwrap_or(rim.order))
            .collect();
        let top = orders.iter().copied().max().unwrap_or(rim.order);
        let edge_orders: EdgeOrders = if orders.iter().all(|&o| o == top) {
            Vec::new()
        } else {
            orders.iter().copied().enumerate().collect()
        };
        let pins = rim
            .pins
            .iter()
            .copied()
            .filter(|(e, _)| chain_list.iter().any(|(c, _)| c == e))
            .collect();
        let named = cage
            .sheet_run(run.chart, run.side)
            .map_err(|e| cage_err(&e))?;
        sides.push(FillSide {
            chart: named.chart,
            side: named.side,
            from: run.from,
            chain: chain_list,
            order: top,
            orders: edge_orders,
            layout: TieLayout { stops, bisect },
            pins,
        });
    }
    let mut kinks = Vec::new();
    let mut bisectors = Vec::new();
    for k in &plan.kinks {
        let b = bisector_at(k.at)?;
        bisectors.push(b);
        kinks.push(KinkColumn {
            chart: k.chart,
            side: k.side,
            along: k.along,
            lambda: k.lambda,
            bisector: b.into(),
        });
    }
    Ok(Laid {
        record,
        plan,
        places,
        cage,
        sides,
        links,
        bounds,
        kinks,
        bisectors,
        tolerance: rim.body.tolerance()?,
    })
}

/// Each smooth kink's cross speed `λ` beside an edge asked G1 or G2 taken down to its room straight
/// across the opening (module notes, step 4): the kernel's `speed_across` from the kink, leaving the
/// neighbour the sheet continues there, over the knot units from rim to rim
/// (`FillPlan::units_across`). `order` is each link's; `tolerance` the body's.
fn slow_to_the_room(
    plan: &mut FillPlan,
    record: &Brep,
    links: &[Link],
    bounds: &[[usize; 2]],
    pins: &[(usize, usize)],
    order: &dyn Fn(usize) -> usize,
    tolerance: f64,
) -> Result<()> {
    let Some(units) = plan.units_across() else {
        return Ok(());
    };
    let curves: Vec<&NurbsCurve> = links.iter().map(|l| &l.curve).collect();
    let mut speeds = Vec::new();
    for k in &plan.kinks {
        cancelled()?;
        let mut least = k.lambda;
        // the links at the kink, each with the kink's fraction along it
        let mut here = vec![(k.at.edge, k.at.at)];
        if k.at.at == 0.0 {
            here.push((back(bounds, k.at.edge), 1.0));
        }
        for (i, f) in here {
            if !plan.smooth(k) || order(i) == 0 {
                continue;
            }
            let l = links.get(i).ok_or(Error::Argument)?;
            let (at, along) = (l.point(l.param(f, true))?, l.tangent(f)?);
            let edge = record.edges.get(l.edge).ok_or(Error::Argument)?;
            let pin = pins.iter().find(|p| p.0 == l.edge).map(|p| p.1);
            // of the edge's faces the sheet continues the one it turns least to leave, whose
            // speed is the least
            for (face, used) in edge_uses(record, edge)? {
                if pin.is_some_and(|p| p != face) {
                    continue;
                }
                let on = record.faces.get(face).ok_or(Error::Argument)?;
                let pcurve = pcurve_curve(&used.pcurve)?;
                let into = into_face(on, &pcurve, used.forward, place_param(l, f)?)?;
                let speed =
                    speed_across(&curves, at, along, -into, units, tolerance).map_err(status)?;
                if let Some(s) = speed {
                    least = least.min(s);
                }
            }
        }
        speeds.push(least);
    }
    for (k, s) in plan.kinks.iter_mut().zip(speeds) {
        k.lambda = s;
    }
    Ok(())
}

/// Pass 1 of the start (module notes, step 6) on `cage`, a cage of `laid`'s layout: the edge rows
/// at G0 on the rim, then the start's roles and solve, opened with `open` where it is flat and folds.
fn pass_one(cage: &TSpline, laid: &Laid, open: bool) -> Result<(TSpline, Vec<Role>)> {
    cancelled()?;
    let sides = &laid.sides;
    let g0: Vec<(usize, Side, usize)> = sides.iter().map(|s| (s.chart, s.side, 0)).collect();
    let (ruled, _) = cage.attach_rule_report(&g0).map_err(|e| cage_err(&e))?;
    if ruled != *cage {
        return Err(declined(
            "the fill's cage needs refining before its sides attach, which its start does not take yet: use more spans".into(),
        ));
    }
    let mut jets_per_side = Vec::new();
    for s in sides {
        cancelled()?;
        jets_per_side.push(rim_jets(
            cage,
            s,
            &laid.links,
            &laid.bounds,
            &|l: &Link, t: f64| -> Result<[f64; 3]> {
                let p = l.point(t)?;
                Ok([p.x, p.y, p.z])
            },
        )?);
    }
    let fits: Vec<RunFit<'_>> = sides
        .iter()
        .zip(&jets_per_side)
        .map(|(s, j)| (s.chart, s.side, 0, j.as_slice()))
        .collect();
    let fitted = cage.fit_sides_on(&fits).map_err(|e| cage_err(&e))?;
    let runs: Vec<(usize, Side)> = sides.iter().map(|s| (s.chart, s.side)).collect();
    let roles = fitted
        .start_roles(&runs, &laid.kinks)
        .map_err(|e| cage_err(&e))?;

    cancelled()?;
    let start = fitted.start_solve(&roles).map_err(|e| cage_err(&e))?;
    if !open {
        return Ok((start, roles));
    }
    let rim = ExactRim::of(&start, laid)?;
    let opened = without_folds(&start, &roles, laid.tolerance, &|at| rim.at(at))?;
    Ok((opened.unwrap_or(start), roles))
}

/// Whether pass 1's start is the fill's own, so a flat one makes a flat fill: every side joined by
/// position. At a higher order the neighbours can take the fill out of its rim's plane, and
/// [`start_pass_two`] looks at what they made.
fn flat_fill(sides: &[FillSide]) -> bool {
    sides.iter().all(|s| s.order == 0)
}

/// The rim as the attachment puts it on the sides joined by position (`tspline::unfold`'s notes, The
/// rim made exact): per side of order 0 its run, its links in the run's order and their ends on the
/// run.
struct ExactRim<'a> {
    links: &'a [Link],
    sides: Vec<(SheetRun, Vec<usize>, Vec<f64>)>,
}

impl ExactRim<'_> {
    fn of<'a>(cage: &TSpline, laid: &'a Laid) -> Result<ExactRim<'a>> {
        let mut sides = Vec::new();
        for s in laid.sides.iter().filter(|s| s.order == 0) {
            let run = cage.sheet_run(s.chart, s.side).map_err(|e| cage_err(&e))?;
            let (order, placed) = placed_links(cage, &run, s, &laid.links, &laid.bounds)?;
            sides.push((run, order, placed));
        }
        Ok(ExactRim {
            links: &laid.links,
            sides,
        })
    }

    /// The rim at `place` and its derivative along the chart's parameter; `None` off these sides.
    fn at(&self, place: RimPlace) -> Option<[PlainVec3; 2]> {
        let (part, (run, order, placed)) = self
            .sides
            .iter()
            .find_map(|s| Some((s.0.part_of(place.chart, place.side)?, s)))?;
        let u = part.in_run(place.at);
        let below = place.below != part.reversed;
        let k = placed.windows(2).position(
            |w| matches!(w, [a, b] if if below { *a < u && u <= *b } else { *a <= u && u < *b }),
        )?;
        let (u0, u1) = (*placed.get(k)?, *placed.get(k + 1)?);
        let l = self.links.get(*order.get(k)?)?;
        let with_loop = runs_with_loop(run.side);
        let f = fraction_in(u, [u0, u1]);
        let t = l.param(f, with_loop);
        let (point, tangent) = (l.point(t).ok()?, l.tangent_at(t).ok()?);
        // the link's parameter runs over its interval as the chart's does over [u0, u1]
        let speed = interval_speed(l.range, [u0, u1], with_loop != part.reversed);
        Some([point.into(), (tangent * speed).into()])
    }
}

/// Where `start`, solved under `roles`, lies in a plane and folds there, the start opened
/// (`TSpline::unfolded`; module notes, step 6). `None` where it does not fold, or cannot be opened:
/// then it is used as it is, and the sheet's notes tell that it turns over. `rim` as
/// `TSpline::unfolded` takes it.
fn without_folds(
    start: &TSpline,
    roles: &[Role],
    tolerance: f64,
    rim: &RimAt<'_>,
) -> Result<Option<TSpline>> {
    let opened = start
        .unfolded(roles, tolerance, rim, &crate::cancel::is_cancelled)
        .map_err(|e| cage_err(&e))?;
    cancelled()?;
    Ok(opened)
}

/// The attachment of `cage` to `record` as a fill makes it (module notes, step 7): each of `sides`
/// at its order, Spread, its pull following the cage's free row all along it. `told` says what the
/// sheet's notes tell: where a fill's own bends tighter than a corner of the rim and where it turns
/// over (`tspline_attach`'s notes, What a fill tells), where a replacement's turns over.
fn side_sheet(
    cage: &TSpline,
    record: &Brep,
    sides: &[FillSide],
    told: Told,
) -> Result<AttachedSheet> {
    let layouts: Vec<TieLayout> = sides.iter().map(|s| s.layout.clone()).collect();
    let orders: Vec<EdgeOrders> = sides.iter().map(|s| s.orders.clone()).collect();
    attached_sheet_of_start(cage, &ties_of(record, sides), &layouts, &orders, told)
}

/// Pass 2 of the start (module notes, step 7) from pass 1's `start`: the attachment at the asked
/// orders locks and fits its rows, and the start is solved again with those held, and with `opening`
/// (the body's tolerance) opened where it is flat and folds. The solved cage, its roles and the
/// attachment it was locked by.
fn pass_two(
    start: &TSpline,
    record: &Brep,
    sides: &[FillSide],
    opening: Option<f64>,
) -> Result<(TSpline, Vec<Role>, AttachedSheet)> {
    let first = side_sheet(start, record, sides, Told::Nothing)?;
    cancelled()?;
    let roles = first
        .cage
        .locked_roles(&first.locked)
        .map_err(|e| cage_err(&e))?;
    let cage = first.cage.start_solve(&roles).map_err(|e| cage_err(&e))?;
    let cage = match opening {
        Some(tolerance) => without_folds(&cage, &roles, tolerance, &|_| None)?.unwrap_or(cage),
        None => cage,
    };
    cancelled()?;
    Ok((cage, roles, first))
}

/// Each side as pass 2 builds its rows (module notes, step 7): every link asked G1 at G2, the
/// rest as asked; a side's orders listed only where its links' differ.
fn start_sides(sides: &[FillSide]) -> Vec<FillSide> {
    let up = |o: usize| if o == 1 { 2 } else { o };
    sides
        .iter()
        .map(|s| {
            let order = up(s.order);
            let orders: EdgeOrders = s.orders.iter().map(|&(i, o)| (i, up(o))).collect();
            let orders = if orders.iter().all(|&(_, o)| o == order) {
                Vec::new()
            } else {
                orders
            };
            FillSide {
                order,
                orders,
                ..s.clone()
            }
        })
        .collect()
}

/// Pass 2 of the start on `start`, pass 1's with its roles `held` (module notes, step 7): as
/// [`pass_two_from`] makes it from that start; or where its sheet turns over, or cannot be made, and
/// that start or the pass's own is flat and folded, from the start opened, if that sheet then does
/// not turn over. The finished sheet decides: a rim that lies in a plane can have neighbours that
/// take its fill out of the plane, sound from a pass 1 that is folded in it. A cancel is passed on.
fn start_pass_two(
    (start, held): (&TSpline, &[Role]),
    record: &Brep,
    sides: &[FillSide],
    tolerance: f64,
) -> Result<(TSpline, Vec<Role>, Option<AttachedSheet>)> {
    let folds = |cage: &TSpline| cage.folds_flat(tolerance).map_err(|e| cage_err(&e));
    // the pass with its sheet, and whether that is whole: made and nowhere turned over
    let finished = |(cage, roles, made): (TSpline, Vec<Role>, Option<AttachedSheet>)| {
        let made = match made {
            Some(sheet) => Ok(sheet),
            None => side_sheet(&cage, record, sides, Told::Fill),
        };
        match made {
            Err(Error::Cancelled) => Err(Error::Cancelled),
            Ok(sheet) => {
                let whole = sheet.turned_over.is_none();
                Ok(((cage, roles, Some(sheet)), whole))
            }
            Err(_) => Ok(((cage, roles, None), false)),
        }
    };
    let smooth = match pass_two_from(start, record, sides, None).and_then(finished) {
        Ok((made, true)) => return Ok(made),
        Ok((made, false)) if folds(start)? || folds(&made.0)? => Ok(made),
        Err(e) if e != Error::Cancelled && folds(start)? => Err(e),
        done => return done.map(|(made, _)| made),
    };
    let opened = without_folds(start, held, tolerance, &|_| None)?;
    // a folded start that nothing opens leads to a sheet that folds, so the asked orders' work on it
    // is spared
    if opened.is_none() && folds(start)? {
        return smooth;
    }
    match pass_two_from(
        opened.as_ref().unwrap_or(start),
        record,
        sides,
        Some(tolerance),
    )
    .and_then(finished)
    {
        Ok((made, true)) => Ok(made),
        Err(Error::Cancelled) => Err(Error::Cancelled),
        Ok(_) | Err(_) => smooth,
    }
}

/// Pass 2 of the start on `start` (module notes, step 7): its rows at G2 where G1 is
/// asked ([`start_sides`]), where the attach rule of those orders leaves the cage as the asked
/// orders' rule does and the G2 attachment and solve succeed; else at the asked orders. The solved
/// cage, its roles at the **asked** orders (each point the asked orders' attachment locks held,
/// every frame point held, the rest free: the points the saved offsets are kept for, module notes,
/// step 7), and, on the G2 rows, that attachment made on the solved cage (the fill's own, which
/// [`sheet_of`] keeps). `opening` as [`pass_two`]'s; with it the asked orders' pass 2 is also taken
/// where the G2 rows' start stays folded: they can hold every point of a ring 3 squares across. A
/// cancel is passed on, never taken for a failure of the G2 rows.
fn pass_two_from(
    start: &TSpline,
    record: &Brep,
    sides: &[FillSide],
    opening: Option<f64>,
) -> Result<(TSpline, Vec<Role>, Option<AttachedSheet>)> {
    let raised = start_sides(sides);
    if raised.as_slice() != sides {
        let ruled = |list: &[FillSide]| rule_of(start, list).map(|r| r.0);
        if matches!((ruled(&raised), ruled(sides)), (Ok(a), Ok(b)) if a == b) {
            // the G2 rows' start, then the attachment at the asked orders on it: its locks are
            // the roles (a G2 row's first inner row is a G1 side's free row)
            let seeded = pass_two(start, record, &raised, opening).and_then(|(cage, _, _)| {
                let sheet = side_sheet(&cage, record, sides, Told::Fill)?;
                let roles = cage.locked_roles(&sheet.locked).map_err(|e| cage_err(&e))?;
                Ok((cage, roles, sheet))
            });
            match seeded {
                Ok((cage, roles, sheet)) => {
                    let folded = match opening {
                        Some(t) => cage.folds_flat(t).map_err(|e| cage_err(&e))?,
                        None => false,
                    };
                    if !folded {
                        return Ok((cage, roles, Some(sheet)));
                    }
                }
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                // the G2 rows only seed the start: the asked orders' pass 2 below
                Err(_) => {}
            }
        }
    }
    let (cage, roles, _) = pass_two(start, record, sides, opening)?;
    Ok((cage, roles, None))
}

/// The rim's points at a side's stations (module notes, step 6), as G0 jets: the chain's vertices
/// placed on the run by arc length between its stops, each edge's map affine; each point
/// `place(link, t)` at the link curve's parameter `t` (its point in space; for Replace's ψ, the
/// face's parameters there).
fn rim_jets(
    cage: &TSpline,
    side: &FillSide,
    links: &[Link],
    bounds: &[[usize; 2]],
    place: &dyn Fn(&Link, f64) -> Result<[f64; 3]>,
) -> Result<Vec<[[f64; 3]; 3]>> {
    let run = cage
        .sheet_run(side.chart, side.side)
        .map_err(|e| cage_err(&e))?;
    let with_loop = runs_with_loop(run.side);
    let (order, placed) = placed_links(cage, &run, side, links, bounds)?;
    let stations = cage
        .side_stations_on(side.chart, side.side)
        .map_err(|e| cage_err(&e))?;
    let mut jets = Vec::new();
    for u in stations {
        let k = placed
            .windows(2)
            .position(|w| matches!(w, [a, b] if *a <= u && u <= *b))
            .ok_or(Error::Argument)?;
        let (Some(&u0), Some(&u1), Some(&li)) = (placed.get(k), placed.get(k + 1), order.get(k))
        else {
            return Err(Error::Argument);
        };
        let l = links.get(li).ok_or(Error::Argument)?;
        let f = if u1 > u0 {
            fraction_in(u, [u0, u1])
        } else {
            0.0
        };
        jets.push([place(l, l.param(f, with_loop))?, [0.0; 3], [0.0; 3]]);
    }
    Ok(jets)
}

/// `side`'s links in the order of its `run`, and where the run's parameter puts their ends, the
/// run's own ends among them, as the attachment places them.
fn placed_links(
    cage: &TSpline,
    run: &SheetRun,
    side: &FillSide,
    links: &[Link],
    bounds: &[[usize; 2]],
) -> Result<(Vec<usize>, Vec<f64>)> {
    let with_loop = runs_with_loop(run.side);
    let count = side.chain.len();
    // the run's links in its own order
    let order: Vec<usize> = (0..count)
        .map(|i| {
            let i = if with_loop { i } else { count - 1 - i };
            step(bounds, side.from, i)
        })
        .collect();
    let curves: Vec<&NurbsCurve> = order
        .iter()
        .filter_map(|&k| links.get(k).map(|l| &l.curve))
        .collect();
    let [lo, hi] = run.range();
    let mut pins = Vec::new();
    for &(i, stop) in &side.layout.stops {
        if run.closed && i == 0 {
            continue;
        }
        let u = cage
            .run_stops(run, &[stop])
            .map_err(|e| cage_err(&e))?
            .first()
            .copied()
            .ok_or(Error::Argument)?;
        let k = if with_loop { i } else { count - i };
        if k == 0 || k == count {
            continue;
        }
        pins.push((k, u));
    }
    pins.sort_by_key(|a| a.0);
    // on the cage's lines, as the attachment places them
    let placed = chain::settled(
        &chain::split_points_pinned(&curves, [lo, hi], &pins).map_err(status)?,
        &cage.run_lines(run),
    );
    Ok((order, placed))
}

/// A rim filled (module notes): the start, then the attachment at the asked orders, with pass 2
/// where an edge asks G1 or G2.
///
/// # Errors
/// [`fill_start`]'s, and `attached_sheet_ordered`'s (among them a run meeting itself, refused by
/// name until its corner is wired there).
pub fn filled_sheet(rim: &FillRim<'_>) -> Result<Filled> {
    let marked = marks::marked(rim)?;
    sheet_of(&marked.rim(rim))
}

/// [`filled_sheet`] on a rim whose marks are cut in (no mark left): at the spans asked, or where that
/// sheet is flat and not sound ([`flat_and_unsound`]) at the fewest more, up to [`FLAT_SPANS`], at
/// which it is (module notes, step 4); at the spans asked where none is.
fn sheet_of(rim: &FillRim<'_>) -> Result<Filled> {
    let asked = sheet_at(rim)?;
    let tolerance = rim.body.tolerance()?;
    let at = |spans| {
        sheet_at(&FillRim {
            spans,
            ..rim.clone()
        })
    };
    sound_at_more_spans(asked, rim.holes.len(), tolerance, |made| made, at)
}

/// `asked`, whose fill `of` reads, or where that is flat and not sound the first sound one `at` more
/// spans (module notes, step 4); `asked` where none is, or the opening has more than one hole.
fn sound_at_more_spans<T>(
    asked: T,
    holes: usize,
    tolerance: f64,
    of: impl Fn(&T) -> &Filled,
    at: impl Fn(usize) -> Result<T>,
) -> Result<T> {
    if holes > 1 || !flat_and_unsound(of(&asked), tolerance)? {
        return Ok(asked);
    }
    for spans in of(&asked).start.plan.spans + 1..=FLAT_SPANS {
        match at(spans) {
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Ok(made) if !flat_and_unsound(of(&made), tolerance)? => return Ok(made),
            Ok(_) | Err(_) => {}
        }
    }
    Ok(asked)
}

/// Whether a fill lies in a plane, and its sheet turns over there or has a face whose control points
/// step back on themselves, which the body check refuses (the kernel's
/// `grid_has_non_monotonic_points_to_rounding`).
fn flat_and_unsound(made: &Filled, tolerance: f64) -> Result<bool> {
    if !made.cage.is_flat(tolerance).map_err(|e| cage_err(&e))? {
        return Ok(false);
    }
    if made.sheet.turned_over.is_some() {
        return Ok(true);
    }
    for f in &made.sheet.faces {
        cancelled()?;
        let points: Option<Vec<Vec3>> = f
            .surface
            .homogeneous()
            .iter()
            .map(|h| h.project().map(Vec3::from))
            .collect();
        let points = points.ok_or(Error::Degenerate)?;
        let [row, _] = f.surface.count();
        if grid_has_non_monotonic_points_to_rounding(&points, row, false, false).map_err(status)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The sheet at `rim`'s spans ([`sheet_of`]).
fn sheet_at(rim: &FillRim<'_>) -> Result<Filled> {
    let start = start_of(rim, None)?;
    let above_g0 = start.sides.iter().any(|s| s.order > 0);
    let (cage, sheet) = if above_g0 {
        let tolerance = rim.body.tolerance()?;
        let first = (&start.cage, start.roles.as_slice());
        let (cage, _, made) = start_pass_two(first, &start.record, &start.sides, tolerance)?;
        let sheet = match made {
            Some(sheet) => sheet,
            None => side_sheet(&cage, &start.record, &start.sides, Told::Fill)?,
        };
        (cage, sheet)
    } else {
        let sheet = side_sheet(&start.cage, &start.record, &start.sides, Told::Fill)?;
        (start.cage.clone(), sheet)
    };
    Ok(Filled { start, cage, sheet })
}

/// A rim filled on `cage`, a cage of the rim's layout as the user has shaped and edited it (its
/// free points moved, its T-mesh split or merged): the start is laid out and solved as
/// [`filled_sheet`]'s, for its ties, and the attachment is made on `cage` with them, so its locked
/// points are fitted to the rim again and its free points kept. Deterministic.
///
/// `rim`'s marks are cut in (no mark left).
///
/// # Errors
/// [`fill_start`]'s; [`Error::Refused`] for a cage not of the rim's layout (as
/// [`fill_start_on`]); `attached_sheet_ordered`'s.
fn filled_sheet_on(rim: &FillRim<'_>, cage: &TSpline) -> Result<Filled> {
    let start = start_of(rim, Some(cage))?;
    same_atlas(&start.cage, &start.sides, cage)?;
    let sheet = side_sheet(cage, &start.record, &start.sides, Told::Fill)?;
    Ok(Filled {
        start,
        cage: cage.clone(),
        sheet,
    })
}

#[cfg(test)]
pub(crate) mod tests;
