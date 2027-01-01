//! Filling a closed loop of exact B-spline curves, rational or not, with tensor B-spline patches
//! whose boundary rows *are* those curves, so that every edge lies on the fill exactly and its
//! pcurve is a straight line in (u, v), affine in the edge's own parameter.
//!
//! The formulation:
//!
//! - **The sides.** The region's corners are the loop's vertices where it turns by more than
//!   [`IsoSpec::corner_turn`]; a side is the chain of edges from one corner to the next, held as
//!   one exact B-spline on `[0, 1]` (each edge, on its own stretch of it by an affine map of its
//!   parameter, raised to the side's degree, the pieces joined at a knot of full multiplicity),
//!   so a vertex where the loop runs straight on (a seam) is never a patch's corner: a patch
//!   corner there would be flat (its two derivatives parallel), degenerate and refused by a
//!   B-rep's checks. A loop with fewer than three corners has four sides of about one length,
//!   each ending at a corner, a vertex or the middle of an edge ([`ring_sides`]).
//! - **The patches.** A loop of four sides `e₀ … e₃` bounds one patch on the unit square: `e₀`
//!   runs along `v = 0` from `u = 0` to 1, `e₁` up `u = 1`, `e₂` back along `v = 1` and `e₃` down
//!   `u = 0`. A loop of three has no `e₃`: the side `u = 0` collapses to the loop's first corner
//!   (a pole, as a three-sided tensor patch must have). A loop of `N ≥ 5` sides is `N`
//!   four-sided patches about a centre point: each side is split at its middle, a spoke runs
//!   from each side's midpoint `M_k` to the centre `C`, and patch `k` has the corners
//!   `V_k, M_k, C, M_{k−1}` (`V_k` the corner where side `k` starts): the first half of side `k`
//!   along `v = 0`, spoke `k` up `u = 1`, spoke `k − 1` back along `v = 1` and the second half of
//!   side `k − 1` down `u = 0`. Each spoke is one row of the two patches it divides, the same
//!   control points in both. A loop with fewer than three corners has no N-gon whose corners
//!   are not flat; it is the ring of structured meshing (an "O-grid"): four patches each on one
//!   side, two meeting at every point of the loop, about one inner patch ([`Quilt::ring`]).
//!   Every edge's pcurve is a straight line on its stretch of a patch's side, affine in its
//!   parameter, to the rounding of the next point.
//! - **Knots beside a cut.** Mapping an edge's parameter onto the unit interval rounds: the knot
//!   0.4 of an edge on `[0.1, 0.7]`, its middle, maps to 0.5000000000000001. Cut at 0.5 it would
//!   leave a half with a knot a rounding error inside its own end. So wherever a curve is cut or
//!   laid on a side, its knots within [`BREAK_TOL`] of the cut (of the unit interval, the
//!   rounding that tolerance stands for; [`cut_tol`] at a side's middle, for a parameter
//!   stored more coarsely than that) are first put exactly on it, and a cut beside one of
//!   the edge's own knots is that knot in the edge's parameter ([`edge_param`]); a piece's ends
//!   never move. Where more knots meet than the degree has room for, the ones too many go with
//!   their control points, which are one point to the same rounding. The boundary is then the
//!   edge's own curve, and its pcurve affine in the edge's parameter, within that rounding of the
//!   parameter; with no knot beside a cut nothing is moved.
//! - **Rational edges** (a circle's arc, as every conic is held) are boundary rows of a rational
//!   patch: the fill works on homogeneous control points `(w·P, w)`. An edge's homogeneous points
//!   may be scaled by a constant without changing its curve or its parameter, so each edge is
//!   scaled for the weights at the loop's corners to agree; that is possible exactly when the
//!   product of the edges' end-to-start weight ratios round the loop is one (SMLib's conics have
//!   weight one at their ends). Where it is not, each edge whose own two end weights differ is
//!   first multiplied, homogeneously, by the linear function of its parameter that evens them:
//!   the factor cancels in the projection, so the edge keeps its curve and its parameter (and its
//!   straight pcurve), one degree higher, and every ratio is then one ([`levelled_edges`]; the
//!   maths is solidcore's `form_fill::level`). Only a loop with such an edge of the highest
//!   degree already is refused for its weights. Inside, the weights are the Coons blend of
//!   the boundary's and stay fixed, so the surface `S = Σ R_ij P_ij`, `R_ij = w_ij N_i N_j / W`,
//!   is linear in the free points and everything below is a linear least-squares problem.
//! - **The spaces.** Every side, each on `[0, 1]` by an affine map of its parameter (which
//!   changes neither the curve nor its pieces), is carried exactly into a common space: one
//!   patch has a space along u holding its two sides that run along u, and one along v; patches
//!   about a centre share one space both ways, which every edge half and spoke runs in. Round a
//!   ring, each patch has its own side's space along the loop and the inner patch only the
//!   refinement's breaks, its sides tied to the ring patches' rows by knot insertion
//!   ([`embedding`]), so no side's breaks reach another's patch. A space
//!   keeps each side's continuity at its breaks (a knot of multiplicity `m` in a side of degree
//!   `p` is one of multiplicity `m + q − p` at degree `q`, NURBS Book §5.5), and the breaks
//!   refinement adds are simple knots, so the fill is as smooth across them as its degree allows.
//!   The degree is the sides' highest, and at least one more than the highest continuity order
//!   n asked (G1 quadratic … G4 quintic), and at least quadratic for guide points, so the fill's own derivatives up to order n are
//!   continuous across the knots refinement adds.
//! - **The start**: each patch is the bilinearly blended Coons patch of its sides (S. A. Coons,
//!   1967), built on the Greville abscissae (a linear function is reproduced exactly there), the
//!   spokes starting as straight lines to the centre, the mean of the midpoints.
//! - **The inside**: with the loop's rows held, the other control points (each patch's interior,
//!   the spokes' and the centre, each once) minimise, by least squares, the misfit to the
//!   conditions plus a vanishing multiple of the patches' fairing energy of order n + 1,
//!   `∫∫ Σ_r C(n+1, r) |∂ᵘʳ ∂ᵥⁿ⁺¹⁻ʳ S|²` (the thin plate `∫∫ |S_uu|² + 2|S_uv|² + |S_vv|²` for G0
//!   and G1, of the control net on the polynomial basis; it alone decides a G0 fill), so the
//!   change of curvature the conditions ask at the edges is spread over the fill. The conditions are those of G^n continuity in the linkage-curve
//!   formulation ([`crate::linkage`]): at stations along an edge, the iso-parameter curve `c`
//!   of the fill leaving across it (σ growing into the fill) must have its height above the
//!   neighbour vanish to order n:
//!   - order 1: `n·c′ = 0` (`n` the neighbour's normal), with weak rows `w·c′ = s`, `t·c′ = a`
//!     (`w` the neighbour's leave direction, `t = n × w` along the edge) that keep the fill
//!     leaving into itself, about as fast: `(a, s)` is the Coons start's own cross derivative
//!     `d` turned about the edge into the neighbour's tangent plane (`a = t·d`, `s` the length of
//!     the rest of `d`). The Coons start is compatible at every corner (its cross derivative there
//!     is the tangent of the side it meets, as any tensor patch's must be: the two share the
//!     corner's next control point), so the target is too wherever that side lies in the
//!     neighbour's tangent plane; a target that is not (`t·c′ = 0` up to the corner) is a
//!     contradiction the least squares can only fold the corner's spans over. They act in the
//!     tangent plane only, so they never pull against the G1 row;
//!   - order k = 2 … n: `n·c⁽ᵏ⁾ = k!·[σᵏ] Σ_m H_m(x(σ))/m!` ([`crate::linkage::Jet::targets`]):
//!     the normal curvature (G2), its rate of change (G3) and that rate's (G4) are the
//!     neighbour's, in the fill's own leave direction. The right-hand side reads `c′ … c⁽ᵏ⁻¹⁾`
//!     from the last solution, so the rows are solved again, a few rounds;
//!   - across a patch's own C0 knot lines (a side's break where it is only C0 in its
//!     parameter), the derivatives either side in the ratio of the crossing sides' speeds
//!     ([`knot_line_rows`]): the fill is tangent continuous there too;
//!   - across each spoke (a curve inside the fill two patches share: [`Seam`]), the two patches'
//!     derivatives away from it opposed up to the linear gluing function of G1 joins at an
//!     N-valent point (C. Loop, J. Peters, J. Hahn):
//!     `∂S_k/∂u + ∂S_{k+1}/∂v = α(t)·∂S/∂t` on the shared parameter t (0 at the edge's
//!     midpoint, 1 at the centre), `α(t) = 2·cos(2π/N)·t`: the patches join tangent there. At
//!     the midpoint `α = 0` (the edge's two halves leave it at the same speed, opposed); at the
//!     centre it is the value the spokes' tangents `d_k` meet when they are any affine image of
//!     the regular N-star, `d_{k−1} + d_{k+1} = 2·cos(2π/N)·d_k`. Parametric C1 (`α = 0`) asks
//!     `d_{k−1} + d_{k+1} = 0` there, which for N other than a multiple of four only `d = 0`
//!     meets: every patch would have a flat corner at the centre. The ring's spokes are glued
//!     alike: at a valence-3 inner corner `α = ±2·cos(2π/3)`, at the loop by what its two sides'
//!     derivatives there ask ([`foot_gluing`]);
//!   - points the fill passes through, located on the last solution (nearest point of any patch)
//!     and fitted again (Hoschek's parameter correction).
//!
//!   At a corner between an edge asking G2 or more and one asking only G0, the G0 edge's own
//!   curvature must be the neighbour's along it (Meusnier), or no surface is G2 there;
//!   [`iso_fill_at_edges`] asks no more than G1 near such a corner.
//!   At a corner where the neighbours' tangent planes disagree no surface is G1 to both, and at
//!   the centre the spokes' tangency conditions overdetermine the patches: the stations near
//!   either are fitted but not held to the angle tolerance.
//! - **Refinement**: while the normals at the stations of the sides running along u (or v) miss
//!   the neighbours' (or each other's across a spoke) by more than the angle tolerance beyond the
//!   edge's own lean out of the neighbour's tangent plane (a fill that holds an edge cannot come
//!   nearer its neighbour than the edge itself does), or a jump
//!   of order 2 … n carried over the loop's size does ([`within_order`]), or the space that way
//!   has too few rows for the conditions from opposite sides to stay apart, the spans that way are
//!   halved (both ways where a point is missed, a patch folds, or the patches share one space),
//!   up to [`MAX_ISO_SPANS`] and the free points one solve takes ([`MAX_BANDED_POINTS`] for one
//!   patch, whose system is banded, and about a centre, whose patches' banded interiors are
//!   eliminated onto the unknowns they share, at most 4000 shared scalar coordinates). A
//!   fill that then still misses the angle tolerance or a point, or folds, is refused; one that
//!   misses only an order above G1 is the closest the finest space holds, its jumps reported
//!   ([`Achieved::jumps`]). Bilinear patches about a centre are seldom smooth across the spokes,
//!   but often within the tolerance on a fine enough space: where the finest isn't, they are
//!   filled again at degree two.
//! - **A crown** fills the middle out along the normals, on control points clear of the rows the
//!   conditions hold, so the loop and the conditions across it do not move. Moved one by one,
//!   they crease the fill where a knot is as many times as the degree;
//!   [`IsoSpec::crease_free`] keeps it tangent there.
//!
//! The fill's boundary is exact, whatever its inside: a station's gap is nought by construction.
//! Input is hostile: sizes are capped and every evaluation checked; nothing here panics.

use crate::bspline::{HPoint, MAX_SPLINE_DEGREE, NurbsSurface, SplineError, SplineResult, check_knots, invalid, segment};
use crate::compare::Stop;
use crate::fill_general::Across;
use crate::fill_solve::Normal;
use crate::linkage::MAX_CONTINUITY;
use crate::prelude::*;
use crate::spline_space::{Cond, Interpolant, Space, embedding};
use cad_geom::det::DetMath;
use cad_values::Vec3;
use solidcore_nurbs::form_fill::level::level_ends;
use solidcore_nurbs::form_fill::ring::{RingEdge, foot_gluing};
use solidcore_nurbs::form_fill::weights_agree;
use solidcore_nurbs::knot_cut::{gather_knots, one_point_within};

/// Most spans of the fill's space.
pub const MAX_ISO_SPANS: usize = 64;
/// Most edges of a loop.
pub const MAX_ISO_EDGES: usize = 16;
/// Most free control points of one solve: of one patch (its system is banded: see
/// [`Quilt::laid`]), or of the patches about a centre (each patch's interior banded, eliminated
/// onto the unknowns the patches share: the block solver).
const MAX_BANDED_POINTS: usize = 6000;
/// Stations per span of a side where conditions are asked and checked.
const STATIONS_PER_SPAN: usize = 6;
/// Stations per control point of a row.
const STATIONS_PER_POINT: usize = 3;
/// Fewest stations along a side.
const MIN_STATIONS: usize = 12;
/// Weight of the weak Hermite rows (in the tangent plane) against the G1 rows.
const HERMITE_WEIGHT: f64 = 0.05;
/// How much heavier the fairing is asked again, in turn, when the normal equations are singular
/// to rounding: along an edge of many knots, the control points only the fairing holds are held so
/// weakly that the factorisation finds no positive pivot. Near that, the factorisation goes through
/// but rounding decides those points and the fill comes out wrinkled: one refused only because it
/// folds is asked again at the first of these ([`iso_fill`]).
const HEAVIER_FAIRING: [f64; 2] = [1e4, 1e6];
/// Rounds of relinearising the rows of order two and up and relocating the points, per order
/// above one (each order's right-hand side reads the lower derivatives of the last solution).
const ROUNDS_PER_ORDER: usize = 2;
/// Rounds when only points are relocated.
const ROUNDS: usize = 3;
/// The share of a side, from a clashing corner or the centre, whose stations are not held to
/// the angle tolerance.
const CLASH_SHARE: f64 = 0.15;
/// The share of a side, from either of its corners, whose stations' mismatches of order two and
/// up are not reported: at a corner the two sides' cross-boundary conditions meet and
/// overdetermine the fill (the compatibility of boundary data at a vertex).
const CORNER_SHARE: f64 = 0.1;
/// How many points each way the fold check samples.
const FOLD_SAMPLES: usize = 24;
/// How far, relative to one, the corners' weights may disagree once the edges are scaled.
const WEIGHT_TOL: f64 = 1e-9;
/// Six-point Gauss–Legendre nodes and weights on `[−1, 1]` (exact to degree 11: the Gram
/// matrices of quintics).
const GAUSS6: [(f64, f64); 6] = [
    (-0.932_469_514_203_152, 0.171_324_492_379_170),
    (-0.661_209_386_466_265, 0.360_761_573_048_139),
    (-0.238_619_186_083_197, 0.467_913_934_572_691),
    (0.238_619_186_083_197, 0.467_913_934_572_691),
    (0.661_209_386_466_265, 0.360_761_573_048_139),
    (0.932_469_514_203_152, 0.171_324_492_379_170),
];

/// One exact homogeneous curve on its share of a directed quad rim side.
/// The curve itself runs on [0, 1].
pub type QuadCapPiece = ([f64; 2], crate::bspline::CurveN<4>);

/// One edge of the loop: a B-spline from the loop's corner before it to the one after (the
/// loop's direction), rational when it has weights.
#[derive(Clone, Debug, PartialEq)]
pub struct IsoEdge {
    pub degree: usize,
    pub knots: Vec<f64>,
    pub points: Vec<Vec3>,
    /// One positive weight per point; `None` for a polynomial edge.
    pub weights: Option<Vec<f64>>,
}

impl IsoEdge {
    /// The edge's parameter interval.
    pub fn domain(&self) -> [f64; 2] {
        [self.knots.get(self.degree).copied().unwrap_or(0.0), self.knots.get(self.points.len()).copied().unwrap_or(0.0)]
    }

    /// The middle of the edge's parameter interval.
    pub fn middle(&self) -> f64 {
        let [a, b] = self.domain();
        0.5 * (a + b)
    }

    /// The unit tangent at parameter `t` (the loop's way), `None` where the edge stops.
    pub fn tangent(&self, t: f64) -> Option<Vec3> {
        let space = Space::new(self.degree, self.knots.clone()).ok()?;
        let h = self.homogeneous();
        let (a, da) = (space.eval(&h, t, 0).ok()?, space.eval(&h, t, 1).ok()?);
        let p = a.project()?;
        ((da.xyz() - p * da.w) * (1.0 / a.w)).normalized()
    }

    /// The homogeneous control points.
    fn homogeneous(&self) -> Vec<HPoint> {
        let w = |i: usize| self.weights.as_ref().and_then(|w| w.get(i)).copied().unwrap_or(1.0);
        self.points.iter().enumerate().map(|(i, p)| HPoint::weighted(*p, w(i))).collect()
    }

    /// The weights at the edge's start and end.
    fn end_weights(&self) -> [f64; 2] {
        let w = self.weights.as_ref();
        [w.and_then(|w| w.first()).copied().unwrap_or(1.0), w.and_then(|w| w.last()).copied().unwrap_or(1.0)]
    }

    /// The same edge at every parameter, one degree higher, with its start's weight at both ends
    /// (solidcore's `level_ends`), its end points kept to the bit. `None` where that does not
    /// exist (the degree is the highest already).
    fn levelled(&self) -> Option<IsoEdge> {
        let h: Vec<[f64; 4]> = self.homogeneous().into_iter().map(|h| [h.x, h.y, h.z, h.w]).collect();
        let (knots, h) = level_ends(self.degree, &self.knots, &h).ok()?;
        let mut points = h.iter().map(|&[x, y, z, w]| HPoint { x, y, z, w }.project()).collect::<Option<Vec<Vec3>>>()?;
        *points.first_mut()? = *self.points.first()?;
        *points.last_mut()? = *self.points.last()?;
        Some(IsoEdge { degree: self.degree + 1, knots, points, weights: Some(h.iter().map(|&[.., w]| w).collect()) })
    }

    /// The homogeneous control points as solidcore's [`RingEdge`] takes them.
    fn ring_points(&self) -> Vec<[f64; 4]> {
        self.homogeneous().into_iter().map(|h| [h.x, h.y, h.z, h.w]).collect()
    }
}

/// What the fill is asked for besides its boundary.
#[derive(Clone, Copy, Debug)]
pub struct IsoSpec<'a> {
    /// How far a point may be from the fill.
    pub tol: f64,
    /// How far (radians) the fill's normal may turn from a G1/G2 neighbour's.
    pub angle_tol: f64,
    /// How full the middle is made (as [`crate::fill::fill_loop`]'s crown).
    pub crown: f64,
    /// Whether the crown keeps the fill tangent across its knot lines, where the crown alone
    /// leaves a crease of a degree or so ([`crease_free`]).
    pub crease_free: bool,
    /// How far (radians) the loop may turn at a vertex for it not to be a corner of the region
    /// (the edges either side are then one side of the fill).
    pub corner_turn: f64,
    /// Points the fill passes through.
    pub points: &'a [Vec3],
    /// The patches' least degree; the edges, the continuity and the points may ask a higher one.
    /// At 1, patches on lines stay bilinear on every loop where halving their spans joins them.
    pub least_degree: usize,
}

/// What a side of a patch is, running the patch's loop counter-clockwise in (u, v) from `uv[0]`
/// to `uv[1]` (a straight line, affine in the curve's parameter between the points of `via`).
#[derive(Clone, Debug, PartialEq)]
pub enum IsoSide {
    /// The piece `[from, to]` of loop edge `edge` (its own parameter, running the loop's way).
    /// `via` holds, in the loop's order, each parameter strictly between them where the (u, v)
    /// line changes speed, with its (u, v) ([`NEAR_BREAK`]).
    Edge { edge: usize, from: f64, to: f64, uv: [[f64; 2]; 2], via: Vec<(f64, [f64; 2])> },
    /// Spoke `spoke` over its parameter `[0, 1]` (from its edge's midpoint to the centre),
    /// run that way (`forward`) or back.
    Spoke { spoke: usize, forward: bool, uv: [[f64; 2]; 2] },
}

/// One patch of the fill and its sides (three around a pole, else four).
#[derive(Clone, Debug, PartialEq)]
pub struct IsoPatch {
    pub surface: NurbsSurface,
    pub sides: Vec<IsoSide>,
}

/// The fill and what it achieved.
#[derive(Clone, Debug, PartialEq)]
pub struct IsoFill {
    pub patches: Vec<IsoPatch>,
    /// Each spoke (a curve inside the fill two patches share) as a curve (degree, knots on
    /// `[0, 1]`, control points and, on a rational fill, weights), from its first end to its
    /// second. Empty for a fill of one patch.
    pub spokes: Vec<IsoEdge>,
    /// Where each spoke starts and ends.
    pub ends: Vec<[SpokeEnd; 2]>,
    /// The fill's vertices inside the loop (the centre, or the inner patch's corners), where
    /// spokes end ([`SpokeEnd::Inner`]).
    pub inner: Vec<Vec3>,
    pub achieved: Achieved,
}

/// Where a spoke ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SpokeEnd {
    /// On loop edge `edge` at its parameter `t`.
    Loop { edge: usize, t: f64 },
    /// At the fill's inner vertex `.0` ([`IsoFill::inner`]).
    Inner(usize),
}

/// What a fill achieves at its stations and points (its boundary is exact).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Achieved {
    /// The largest angle (radians) between the fill's normal and a G1/G2 neighbour's (or, across
    /// a spoke, between the two patches') at a station held to the tolerance, and at any station.
    pub normal_deviation: f64,
    pub normal_deviation_all: f64,
    /// The largest angle (radians) by which the fill's normal at a station held to the tolerance
    /// misses the neighbour's beyond the edge's own lean out of the neighbour's tangent plane
    /// there (the fill holds the edge, so it can come no nearer): what the angle tolerance is
    /// held to.
    pub normal_excess: f64,
    /// `jumps[k]`, k = 2 … 4: the largest jump, clear of the loop's corners, of the k-th
    /// derivative of the linkage curves' height above the neighbour per unit length of their
    /// foot (`(n·c⁽ᵏ⁾ − target) / |x₁|ᵏ`, 1/lengthᵏ⁻¹) across the edges asked for order k or more:
    /// the normal curvature (k = 2), its rate of change (3) and that rate's (4). Zero below 2.
    pub jumps: [f64; MAX_CONTINUITY + 1],
    /// The farthest point from the fill.
    pub point_deviation: f64,
    /// The corners where [`iso_fill_at_edges`] asked no more than G1 of a neighbour asking G2 or
    /// more, for what the G0 edge there allows; 0 from [`iso_fill`].
    pub edge_corners: usize,
}

/// A curve on `[0, 1]`, on homogeneous control points.
#[derive(Clone, Debug)]
struct Curve {
    space: Space,
    points: Vec<HPoint>,
}

/// The piece `[a, b]` of `edge` (homogeneous points scaled by `scale`), on `[0, 1]` (run
/// backwards when `reverse`).
fn on_unit(edge: &IsoEdge, scale: f64, [a, b]: [f64; 2], reverse: bool) -> SplineResult<Curve> {
    let h: Vec<HPoint> = edge.homogeneous().into_iter().map(|q| q * scale).collect();
    piece_on_unit(edge.degree, &edge.knots, &h, [a, b], reverse)
}

/// The piece `[a, b]` of the curve of degree `p` on `knots` and homogeneous points `h`, on
/// `[0, 1]` (run backwards when `reverse`).
fn piece_on_unit(p: usize, knots: &[f64], h: &[HPoint], [a, b]: [f64; 2], reverse: bool) -> SplineResult<Curve> {
    let (mut knots, mut points) = segment(p, knots, h, a, b)?;
    // A knot a rounding error inside an end of the piece is that end.
    let one_point = one_point_within(&points, ONE_POINT);
    gather_knots(p, &mut knots, &mut points, &[], BREAK_TOL * (b - a), one_point);
    let map = |k: f64| if reverse { (b - k) / (b - a) } else { (k - a) / (b - a) };
    let mut knots: Vec<f64> = knots.iter().map(|k| map(*k)).collect();
    if reverse {
        knots.reverse();
        points.reverse();
    }
    // The ends exactly on the unit interval (the map's rounding).
    for k in knots.iter_mut().take(p + 1) {
        *k = 0.0;
    }
    let n = knots.len();
    for k in knots.iter_mut().skip(n - p - 1) {
        *k = 1.0;
    }
    Ok(Curve { space: Space::new(p, knots)?, points })
}

/// The straight line from `a` to `b` on `[0, 1]`, homogeneous (a spoke's start, or a pole when
/// the points are one).
fn line(a: HPoint, b: HPoint) -> SplineResult<Curve> {
    Ok(Curve { space: Space::polynomial(1, 0.0, 1.0)?, points: vec![a, b] })
}

/// The breaks of a space: its distinct knots.
fn breaks(s: &Space) -> Vec<f64> {
    let mut out: Vec<f64> = s.knots().to_vec();
    out.dedup();
    out
}

/// Breaks of different sides closer than this (on `[0, 1]`) are one break: the rounding of
/// mapping each side's parameter onto the unit interval.
const BREAK_TOL: f64 = 1e-12;

/// How close (on `[0, 1]`) a break of one side of a patch may be to a break of the opposite
/// side before the two are made one, when the fit fails with both kept. Kept apart they leave a
/// span that short in the patch's space, with an energy so far out of scale that the equations
/// are singular (#37171: breaks 2·10⁻⁵ apart).
const NEAR_BREAK: f64 = 1e-3;

/// The most [`cut_tol`] is of a piece, however coarsely its parameter is stored: moving a knot
/// so little moves the curve by that share of its length, well within a face's tolerance.
const MOST_CUT_TOL: f64 = 1e-9;

/// How far (mm) a side may move where a knot gathered on a cut takes a control point with it: a
/// tenth of the kernel's distance for one point.
const ONE_POINT: f64 = 1e-7;

/// `c` with each knot within [`BREAK_TOL`] of one of `breaks` (increasing) moved onto it, and
/// each within it of an end of the domain onto the end; the ends themselves never move. Knots
/// that then repeat more often than the degree allows go with their control points (solidcore's
/// `gather_knots`), so a valid curve stays one.
fn snapped(c: &Curve, breaks: &[f64]) -> SplineResult<Curve> {
    snapped_within(c, breaks, BREAK_TOL)
}

/// [`snapped`] within `tol`.
fn snapped_within(c: &Curve, breaks: &[f64], tol: f64) -> SplineResult<Curve> {
    let p = c.space.degree();
    let (mut knots, mut points) = (c.space.knots().to_vec(), c.points.clone());
    let one_point = one_point_within(&points, ONE_POINT);
    if !gather_knots(p, &mut knots, &mut points, breaks, tol, one_point) {
        return Ok(c.clone());
    }
    Ok(Curve { space: Space::new(p, knots)?, points })
}

/// One space holding every curve, of degree `q` (at least each curve's), and each curve's
/// control points there. Each break of a curve keeps that curve's continuity there: a knot of
/// multiplicity `m` in a curve of degree `p` is one of multiplicity `m + q − p` in the space (as
/// raising the degree needs, NURBS Book §5.5), the most any curve asks (breaks within
/// [`BREAK_TOL`] made one, [`snapped`]: of different curves the most either asks, of one curve
/// all it has there); the breaks `extra` adds are simple knots. Exact: the space contains every
/// curve, which is carried into it by [`carried`].
fn compatible(curves: &[&Curve], extra: &[f64], q: usize) -> SplineResult<(Space, Vec<Vec<HPoint>>)> {
    let q = curves.iter().map(|s| s.space.degree()).max().unwrap_or(1).max(q);
    // Where the breaks are, the first of those within the tolerance of each other.
    let mut canonical: Vec<f64> = Vec::new();
    for c in curves {
        for (x, _) in interior_knots(&c.space) {
            if !canonical.iter().any(|y| (*y - x).abs() <= BREAK_TOL) {
                canonical.push(x);
            }
        }
    }
    // A curve's break within the tolerance of one `extra` adds is that break exactly: refined
    // beside it, the space would have a span of a rounding error, its energy out of all scale
    // (#27981: a side's joint at 0.5000000000000002, the refinement's middle at 0.5).
    for x in &mut canonical {
        if let Some(b) = extra.iter().copied().find(|b| (*b - *x).abs() <= BREAK_TOL) {
            *x = b;
        }
    }
    canonical.sort_by(f64::total_cmp);
    canonical.dedup();
    let curves = curves.iter().map(|c| snapped(c, &canonical)).collect::<SplineResult<Vec<Curve>>>()?;
    // How often each is repeated, from the curves as they now are: the space holds them.
    let mut need: Vec<(f64, usize)> = Vec::new();
    for c in &curves {
        let p = c.space.degree();
        for (x, m) in interior_knots(&c.space) {
            let k = (m + q - p).min(q);
            match need.iter_mut().find(|(y, _)| *y == x) {
                Some((_, have)) => *have = (*have).max(k),
                None => need.push((x, k)),
            }
        }
    }
    need.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut knots = vec![0.0; q + 1];
    for &(x, k) in &need {
        knots.extend(std::iter::repeat_n(x, k));
    }
    knots.extend(std::iter::repeat_n(1.0, q + 1));
    let target = Space::new(q, knots)?.refined(extra)?;
    let out = curves.iter().map(|c| carried(&c.space, &c.points, &target)).collect::<SplineResult<_>>()?;
    Ok((target, out))
}

/// `c` with its breaks within [`NEAR_BREAK`] of one of `onto`'s moved onto it, and where each
/// of `c`'s interior breaks went, `[from, to]` (none when no break moved). Only a break of full
/// multiplicity is moved onto one: the curve is separate splines either side of it, so its control
/// points and shape stay and only the pieces' share of `[0, 1]` changes. The simpler knots inside
/// such a piece go along in proportion; left where they are, they would bend it. A break with
/// another of `c`'s own within [`NEAR_BREAK`] of where it is or would go stays.
fn aligned(onto: &Curve, c: &Curve) -> SplineResult<(Curve, Vec<[f64; 2]>)> {
    let p = c.space.degree();
    let (own, theirs, full) = (breaks(&c.space), breaks(&onto.space), interior_knots(&c.space));
    let is_full = |x: f64| full.iter().any(|&(k, m)| k == x && m >= p);
    let mut to = own.clone();
    for (w, moved) in own.windows(3).zip(to.iter_mut().skip(1)) {
        let &[before, x, after] = w else { continue };
        if !is_full(x) {
            continue;
        }
        let Some(y) = theirs.iter().copied().filter(|y| (y - x).abs() <= NEAR_BREAK).min_by(|a, b| (a - x).abs().total_cmp(&(b - x).abs())) else {
            continue;
        };
        if x - before > NEAR_BREAK && after - x > NEAR_BREAK && y - before > NEAR_BREAK && after - y > NEAR_BREAK {
            *moved = y;
        }
    }
    if to == own {
        return Ok((c.clone(), Vec::new()));
    }
    let ends: Vec<[f64; 2]> = own.iter().zip(&to).filter(|(x, _)| is_full(**x)).map(|(x, y)| [*x, *y]).collect();
    for (x, y) in own.iter().zip(to.iter_mut()).filter(|(x, _)| !is_full(**x)) {
        *y = mapped(&ends, *x);
    }
    let knots = c.space.knots().iter().map(|k| own.iter().zip(&to).find(|(x, _)| *x == k).map_or(*k, |(_, y)| *y)).collect();
    let interior = own.len().saturating_sub(2);
    let map = own.iter().zip(&to).skip(1).take(interior).map(|(x, y)| [*x, *y]).collect();
    Ok((Curve { space: Space::new(p, knots)?, points: c.points.clone() }, map))
}

/// Where the fraction `g` of a loop side lies on its patch's side under `map`, the piecewise
/// linear map through (0, 0), its `[from, to]` points in order, and (1, 1).
fn mapped(map: &[[f64; 2]], g: f64) -> f64 {
    let mut lo = [0.0, 0.0];
    for &hi in map.iter().chain(std::iter::once(&[1.0, 1.0])) {
        if g == hi[0] {
            return hi[1];
        }
        if g < hi[0] {
            if lo[0] == lo[1] && hi[0] == hi[1] {
                return g;
            }
            return lo[1] + (hi[1] - lo[1]) * (g - lo[0]) / (hi[0] - lo[0]);
        }
        lo = hi;
    }
    g
}

/// The distinct interior knots of a space and how often each is repeated.
fn interior_knots(s: &Space) -> Vec<(f64, usize)> {
    let [a, b] = s.domain();
    let mut out: Vec<(f64, usize)> = Vec::new();
    for &k in s.knots().iter().filter(|k| **k > a && **k < b) {
        match out.last_mut() {
            Some((x, m)) if *x == k => *m += 1,
            _ => out.push((k, 1)),
        }
    }
    out
}

/// The control points in `to` of the curve with control points `ctrl` in `from`, which `to`
/// contains: the curve interpolated at `to`'s Greville abscissae (where the interpolation
/// problem is uniquely solvable, Schoenberg–Whitney), which is the curve itself since it lies in
/// the space; its end points are the curve's own.
fn carried(from: &Space, ctrl: &[HPoint], to: &Space) -> SplineResult<Vec<HPoint>> {
    let conds: Vec<Cond> = greville(to).into_iter().map(|t| Cond { t, der: 0 }).collect();
    let data = conds.iter().map(|c| from.eval(ctrl, c.t, 0)).collect::<SplineResult<Vec<HPoint>>>()?;
    let mut points = Interpolant::new(to.clone(), conds)?.fit(&data)?;
    if let (Some(f), Some(first)) = (points.first_mut(), ctrl.first()) {
        *f = *first;
    }
    if let (Some(l), Some(last)) = (points.last_mut(), ctrl.last()) {
        *l = *last;
    }
    Ok(points)
}

/// The Greville abscissae of a space (where its splines reproduce a linear function).
fn greville(s: &Space) -> Vec<f64> {
    let (p, k) = (s.degree(), s.knots());
    (0..s.count()).map(|i| (1..=p).map(|r| k.get(i + r).copied().unwrap_or(0.0)).sum::<f64>() / p as f64).collect()
}

/// A stretch of a loop edge on one side of the region: edge `edge` over its parameters
/// `range` (the loop's way), on the fraction `at` of the side.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SidePiece {
    edge: usize,
    range: [f64; 2],
    at: [f64; 2],
}

/// The region's sides (module docs): the chains of edges between the loop's corners, the first
/// starting at a corner; four sides of about one length ([`ring_sides`]) when the loop has fewer
/// than three corners. And whether it has three or more.
fn loop_sides(edges: &[IsoEdge], corner_turn: f64) -> (Vec<Vec<SidePiece>>, bool) {
    let n = edges.len();
    let whole = |k: usize| SidePiece { edge: k, range: edges.get(k).map_or([0.0, 1.0], IsoEdge::domain), at: [0.0, 1.0] };
    // A corner where edge k starts: the tangents either side differ by more than the turn.
    let corner: Vec<bool> = (0..n)
        .map(|k| {
            let (Some(a), Some(b)) = (edges.get((k + n - 1) % n), edges.get(k)) else { return true };
            match (a.tangent(a.domain()[1]), b.tangent(b.domain()[0])) {
                (Some(x), Some(y)) => x.dot(y) < corner_turn.det_cos(),
                _ => true,
            }
        })
        .collect();
    let corners: Vec<usize> = (0..n).filter(|k| corner.get(*k).copied().unwrap_or(true)).collect();
    if corners.len() < 3 {
        return (ring_sides(edges, &corner).unwrap_or_else(|| (0..n).map(|k| vec![whole(k)]).collect()), false);
    }
    // Each edge's share of its side: its control polygon's length (any positive measure keeps the
    // side exact; this one keeps its speed near the edges' own).
    let length = |k: usize| edges.get(k).map_or(0.0, |e| e.points.windows(2).map(|w| w[0].dist(w[1])).sum::<f64>()).max(f64::MIN_POSITIVE);
    // About a centre each side is cut at its middle: a joint within the rounding of it is there,
    // or the side after it would have a sliver of its edge in the half before.
    let halved = corners.len() > 4;
    let mut sides = Vec::with_capacity(corners.len());
    for (c, &first) in corners.iter().enumerate() {
        let next = corners.get((c + 1) % corners.len()).copied().unwrap_or(first);
        let count = (next + n - first - 1) % n + 1;
        let chain: Vec<usize> = (0..count).map(|i| (first + i) % n).collect();
        let total: f64 = chain.iter().map(|k| length(*k)).sum();
        let mut from = 0.0;
        let mut side = Vec::with_capacity(chain.len());
        for (i, &k) in chain.iter().enumerate() {
            let mut to = if i + 1 == chain.len() { 1.0 } else { from + length(k) / total };
            if halved && from < 0.5 && (to - 0.5).abs() <= BREAK_TOL {
                to = 0.5;
            }
            side.push(SidePiece { at: [from, to], ..whole(k) });
            from = to;
        }
        sides.push(side);
    }
    (sides, true)
}

/// The four sides of the ring on a loop with fewer than three corners (module docs), four
/// stretches of the loop of about one length, every corner ending one: solidcore's
/// `form_fill::ring::ring_sides` on the edges' homogeneous points. `None` when the loop has no
/// length.
fn ring_sides(edges: &[IsoEdge], corner: &[bool]) -> Option<Vec<Vec<SidePiece>>> {
    let homogeneous: Vec<Vec<[f64; 4]>> = edges.iter().map(IsoEdge::ring_points).collect();
    let ring: Vec<RingEdge<'_>> = edges.iter().zip(&homogeneous).map(|(e, points)| RingEdge { degree: e.degree, knots: &e.knots, points }).collect();
    let sides = solidcore_nurbs::form_fill::ring::ring_sides(&ring, corner)?;
    Some(sides.into_iter().map(|side| side.into_iter().map(|p| SidePiece { edge: p.edge, range: p.range, at: p.at }).collect()).collect())
}

/// A side as one curve on `[0, 1]` (module docs): its edges (homogeneous points scaled by
/// `scales`) each carried exactly into the side's degree and laid on its stretch, joined at
/// knots of full multiplicity.
fn side_curve(edges: &[IsoEdge], scales: &[f64], side: &[SidePiece]) -> SplineResult<Curve> {
    let mut parts = Vec::with_capacity(side.len());
    for sp in side {
        let e = edges.get(sp.edge).ok_or_else(|| SplineError::Invalid("a side's edge".into()))?;
        let part = on_unit(e, scales.get(sp.edge).copied().unwrap_or(1.0), sp.range, false)?;
        // On the side the piece is shorter: its knots that would lie within the rounding of a
        // joint there are at the joint.
        parts.push(snapped_within(&part, &[], BREAK_TOL / (sp.at[1] - sp.at[0]))?);
    }
    let q = parts.iter().map(|c| c.space.degree()).max().unwrap_or(1);
    let mut knots = vec![0.0; q + 1];
    let mut points: Vec<HPoint> = Vec::new();
    for (i, (part, sp)) in parts.iter().zip(side).enumerate() {
        let (space, rows) = compatible(&[part], &[], q)?;
        let [a, b] = sp.at;
        let interior = space.knots().iter().skip(q + 1).take(space.count().saturating_sub(q + 1));
        knots.extend(interior.map(|x| a + (b - a) * x));
        let row = rows.into_iter().next().ok_or_else(|| SplineError::Invalid("a side's piece".into()))?;
        // The joint's point is the previous piece's last.
        points.extend(row.into_iter().skip(usize::from(i > 0)));
        knots.extend(std::iter::repeat_n(b, if i + 1 == side.len() { q + 1 } else { q }));
    }
    Ok(Curve { space: Space::new(q, knots)?, points })
}

/// A piece of a loop edge on a patch's side: `piece` (fraction `piece.at` of loop side `side_of`),
/// on patch `patch`'s side `side` over the fraction `along` of it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Piece {
    piece: SidePiece,
    side_of: usize,
    patch: usize,
    side: usize,
    along: [f64; 2],
}

impl Piece {
    /// The edge's parameter at fraction `x` of the piece.
    fn param(&self, x: f64) -> f64 {
        let [a, b] = self.piece.range;
        if x == 0.0 {
            a
        } else if x == 1.0 {
            b
        } else {
            a + (b - a) * x
        }
    }
}

/// How near (on its side's `[0, 1]`) a knot of the side's piece `sp` is to a cut for it to be at the
/// cut: [`BREAK_TOL`], or more where the edge's parameter runs far from zero for its length. Each
/// knot there is stored to a unit in the last place of its own size, not of the length, so the
/// middle knot of an edge on `[100000.1, 100000.7]` is some 1e-11 of the edge off its middle.
fn cut_tol(sp: &SidePiece) -> f64 {
    let ([g0, g1], [r0, r1]) = (sp.at, sp.range);
    let stored = 8.0 * f64::EPSILON * r0.abs().max(r1.abs()) / (r1 - r0);
    BREAK_TOL.max(stored.min(MOST_CUT_TOL) * (g1 - g0))
}

/// The parameter of its edge at the fraction `g` of a side, on the side's piece `sp`: its ends
/// exactly, and one of the edge's own knots exactly where one is within [`cut_tol`] of `g`. A
/// face's edge that ended a rounding error off its curve's knot would have a span of that error.
fn edge_param(edges: &[IsoEdge], sp: &SidePiece, g: f64) -> f64 {
    let ([g0, g1], [r0, r1]) = (sp.at, sp.range);
    if g == g0 {
        return r0;
    }
    if g == g1 {
        return r1;
    }
    let t = r0 + (r1 - r0) * (g - g0) / (g1 - g0);
    let near = cut_tol(sp) * (r1 - r0) / (g1 - g0);
    let own = edges.get(sp.edge).map_or(&[][..], |e| e.knots.as_slice());
    let beside = own.iter().copied().filter(|k| *k > r0 && *k < r1 && (k - t).abs() <= near);
    beside.min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs())).unwrap_or(t)
}

/// The edges' pieces on the loop side `side_of` between its fractions `lo` and `hi`, on patch
/// `patch`'s side `side`, the fraction `lo` of the loop side at the patch side's start and `hi`
/// at its end.
fn pieces_between(edges: &[IsoEdge], side: &[SidePiece], side_of: usize, [lo, hi]: [f64; 2], patch: usize, s: usize) -> Vec<Piece> {
    let mut out = Vec::new();
    for sp in side {
        let [g0, g1] = sp.at;
        let (a, b) = (g0.max(lo), g1.min(hi));
        if !(a < b) {
            continue;
        }
        let piece = SidePiece { edge: sp.edge, range: [edge_param(edges, sp, a), edge_param(edges, sp, b)], at: [a, b] };
        out.push(Piece { piece, side_of, patch, side: s, along: [(a - lo) / (hi - lo), (b - lo) / (hi - lo)] });
    }
    out
}

/// Where on the loop the fraction `g` of a side is: (edge, its parameter).
fn on_side(edges: &[IsoEdge], side: &[SidePiece], g: f64) -> Option<(usize, f64)> {
    let sp = side.iter().find(|sp| sp.at[0] <= g && g <= sp.at[1])?;
    Some((sp.edge, edge_param(edges, sp, g)))
}

/// A tensor patch in the fill's spaces along u and v, control point `(i, j)` (i along u) at
/// `i + c·j`, `c` the u space's count, with its fixed weights.
#[derive(Clone, Debug)]
struct Patch {
    spaces: [Space; 2],
    net: Vec<Vec3>,
    basis: solidcore_nurbs::form_fill::basis::TensorBasis,
    rational: bool,
    /// The patch collapses along `u = 0` (a three-sided patch).
    pole: bool,
}

impl Patch {
    /// The control points along u and along v.
    fn counts(&self) -> [usize; 2] {
        [self.spaces[0].count(), self.spaces[1].count()]
    }

    fn flat(&self, i: usize, j: usize) -> usize {
        i + self.spaces[0].count() * j
    }

    fn at(&self, i: usize, j: usize) -> Vec3 {
        self.net.get(self.flat(i, j)).copied().unwrap_or(Vec3::ZERO)
    }

    fn weight(&self, i: usize, j: usize) -> f64 {
        self.basis.weight(i, j).unwrap_or(1.0)
    }

    /// The coefficients of `∂^(du+dv) S / ∂u^du ∂v^dv` at (u, v) on each control point it
    /// depends on: `(i, j, coefficient)`. On a rational patch these are the derivatives of the
    /// rational basis `R_ij = w_ij N_i N_j / W`, by the Leibniz rule for `w_ij N_i N_j = R_ij W`:
    /// `R^(a,b) = (f^(a,b) − Σ_{(k,l) ≠ (0,0)} C(a,k) C(b,l) W^(k,l) R^(a−k,b−l)) / W`.
    fn row(&self, u: f64, v: f64, du: usize, dv: usize) -> SplineResult<Vec<(usize, usize, f64)>> {
        self.row_sided(u, v, du, dv, [false; 2])
    }

    /// One-sided coefficients from the kernel's fixed rational basis.
    fn row_sided(&self, u: f64, v: f64, du: usize, dv: usize, left: [bool; 2]) -> SplineResult<Vec<(usize, usize, f64)>> {
        self.basis.row([u, v], [du, dv], left).map_err(|e| SplineError::Invalid(e.to_string()))
    }
    fn eval(&self, u: f64, v: f64, du: usize, dv: usize) -> SplineResult<Vec3> {
        self.basis
            .apply(&self.net, &self.row(u, v, du, dv)?, |p| [p.x, p.y, p.z])
            .map(|[x, y, z]| Vec3::new(x, y, z))
            .map_err(|e| SplineError::Invalid(e.to_string()))
    }

    fn normal(&self, u: f64, v: f64) -> Option<Vec3> {
        self.basis.normal(&self.net, [u, v], |p| [p.x, p.y, p.z]).map(|[x, y, z]| Vec3::new(x, y, z))
    }
    fn surface(&self) -> SplineResult<NurbsSurface> {
        let [cu, cv] = self.counts();
        let ctrl: Vec<HPoint> =
            (0..cv).flat_map(|j| (0..cu).map(move |i| (i, j))).map(|(i, j)| HPoint::weighted(self.at(i, j), self.weight(i, j))).collect();
        let [su, sv] = &self.spaces;
        NurbsSurface::from_homogeneous([su.degree(), sv.degree()], [su.knots().to_vec(), sv.knots().to_vec()], ctrl)
    }
}

/// Where side `s` of a patch runs on the unit square: (u, v) at its start and end.
fn side_uv(s: usize) -> [[f64; 2]; 2] {
    match s {
        0 => [[0.0, 0.0], [1.0, 0.0]],
        1 => [[1.0, 0.0], [1.0, 1.0]],
        2 => [[1.0, 1.0], [0.0, 1.0]],
        _ => [[0.0, 1.0], [0.0, 0.0]],
    }
}

/// At fraction `t` of side `s`: (u, v), and the derivative across into the patch
/// (`(du, dv, sign)`: the order taken along u or v, and its sign).
fn station_on(s: usize, t: f64) -> ([f64; 2], (usize, usize, f64)) {
    let [a, b] = side_uv(s);
    let uv = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
    let across = match s {
        0 => (0, 1, 1.0),
        1 => (1, 0, -1.0),
        2 => (0, 1, -1.0),
        _ => (1, 0, 1.0),
    };
    (uv, across)
}

/// The fill's control points: the patches, and which of their points are free (each free point
/// one unknown, a spoke's or the centre's shared by the patches it bounds).
struct Quilt {
    patches: Vec<Patch>,
    /// Per patch, per control point: its unknown, `None` where the loop holds it or it is tied.
    slots: Vec<Vec<Option<usize>>>,
    /// Per patch, its control points (flat index) that are a sum of unknowns: a ring patch's
    /// row on an inner side, the inner patch's points of that side carried into the ring
    /// patch's space ([`Quilt::ring`]).
    tied: Vec<std::collections::BTreeMap<usize, Vec<(usize, f64)>>>,
    unknowns: usize,
    /// The loop edges' pieces on the patches' sides.
    pieces: Vec<Piece>,
    /// The curves inside the fill two patches share, each joined G1 across.
    spokes: Vec<Seam>,
    /// The fill's vertices inside the loop: a patch and its control point there.
    inner: Vec<(usize, usize, usize)>,
    /// How the fill's middle is crowned.
    layout: Layout,
    /// Per loop side, the map from its fraction to its patch side's ([`mapped`]) where breaks
    /// were moved (one patch only: [`aligned`]); empty where none.
    maps: Vec<Vec<[f64; 2]>>,
}

impl Quilt {
    /// Where fraction `x` of piece `pc` lies along its patch's side.
    fn along(&self, pc: &Piece, x: f64) -> f64 {
        let t = pc.along[0] + (pc.along[1] - pc.along[0]) * x;
        match self.maps.get(pc.side_of) {
            // A one-patch side's piece lies on its patch side as on its loop side.
            Some(map) if !map.is_empty() => mapped(map, t),
            _ => t,
        }
    }
}

/// How the region is laid out in patches (module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Layout {
    /// One patch on three or four sides.
    One,
    /// N patches about a centre.
    Centre,
    /// Four patches round the loop and one inside them.
    Ring,
}

/// A curve inside the fill shared by two patches: it runs along side `a.1` of patch `a.0` in that
/// side's direction (`t` from 0 to 1) and back along side `b.1` of patch `b.0`. Across it, with
/// `D_a`, `D_b` each patch's derivative across it away from itself and `L` the derivative along it,
/// `D_a + β(t)·D_b = α(t)·L`: the linear gluing of a G1 join, `α` and `β` linear between their
/// values at the ends (module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seam {
    a: (usize, usize),
    b: (usize, usize),
    alpha: [f64; 2],
    beta: [f64; 2],
    ends: [SpokeEnd; 2],
    /// Whether the foot at `t = 0` is an out-of-plane boundary kink: no G1 join across the spoke
    /// at `t = 0` can keep the spoke in the opening, so stations within [`CLASH_SHARE`] of `t = 0`
    /// are left free of the seam's G1 row and angle check.
    kink_start: bool,
}

impl Seam {
    /// Where on each patch's side the seam is at its parameter `t`.
    fn at(&self, t: f64) -> ([f64; 2], [f64; 2]) {
        (station_on(self.a.1, t).0, station_on(self.b.1, 1.0 - t).0)
    }

    /// The gluing functions at `t`.
    fn gluing(&self, t: f64) -> (f64, f64) {
        let lerp = |x: [f64; 2]| x[0] + (x[1] - x[0]) * t;
        (lerp(self.alpha), lerp(self.beta))
    }

    /// Whether `t` is within `share` of an end inside the loop (an inner vertex).
    fn near_inner(&self, t: f64, share: f64) -> bool {
        (matches!(self.ends[0], SpokeEnd::Inner(_)) && t < share) || (matches!(self.ends[1], SpokeEnd::Inner(_)) && t > 1.0 - share)
    }

    /// Whether `t` is within `share` of an out-of-plane kink foot at `t = 0`.
    fn near_kink(&self, t: f64, share: f64) -> bool {
        self.kink_start && t < share
    }
}

/// The derivative of order one along side `s` of the unit square, in its running direction:
/// `(du, dv, sign)`.
fn along_side(s: usize) -> (usize, usize, f64) {
    match s {
        0 => (1, 0, 1.0),
        1 => (0, 1, 1.0),
        2 => (1, 0, -1.0),
        _ => (0, 1, -1.0),
    }
}

/// The gluing function `α` at an end of a seam at an inner vertex of `valence` patches: the value
/// the regular characteristic map meets there, `2·cos(2π/m)` with the seam's parameter running
/// towards the vertex (`towards`), its opposite running away (module docs).
fn characteristic(valence: usize, towards: bool) -> f64 {
    let a = 2.0 * (std::f64::consts::TAU / valence.max(1) as f64).det_cos();
    if towards { a } else { -a }
}

/// The constants each edge's homogeneous points are scaled by so that the weights agree at every
/// corner of the loop but its first, where the last edge ends at the weight given second: one
/// where they agree there too.
fn chained_scales(edges: &[IsoEdge]) -> (Vec<f64>, f64) {
    let mut scales = Vec::with_capacity(edges.len());
    let mut c = 1.0 / edges.first().map_or(1.0, |e| e.end_weights()[0]);
    for (k, e) in edges.iter().enumerate() {
        if k > 0 {
            let [_, before] = edges.get(k - 1).map_or([1.0; 2], IsoEdge::end_weights);
            c *= before / e.end_weights()[0];
        }
        scales.push(c);
    }
    let closing = edges.last().map_or(1.0, |e| e.end_weights()[1]) * scales.last().copied().unwrap_or(1.0);
    (scales, closing)
}

/// Whether the scales of [`chained_scales`] close the loop with this weight.
fn closes(closing: f64) -> bool {
    closing.is_finite() && (closing - 1.0).abs() <= WEIGHT_TOL
}

/// The constants each edge's homogeneous points are scaled by so that the weights at every
/// corner of the loop agree (module docs); refused when no such constants exist, which is where
/// [`levelled_edges`] could not even an edge's end weights.
fn corner_scales(edges: &[IsoEdge]) -> SplineResult<Vec<f64>> {
    let (scales, closing) = chained_scales(edges);
    if !closes(closing) {
        return Err(SplineError::Unsupported(
            "a patch on rational edges whose weights at the loop's corners cannot be made to agree (their end-to-start ratios round the loop multiply to more or less than one)".into(),
        ));
    }
    Ok(scales)
}

/// The loop with every edge whose own two end weights differ made one of equal end weights
/// ([`IsoEdge::levelled`]: the same curve at the same parameters), where scaling the edges by
/// constants cannot make the weights agree at the corners of `sides`; `None` where it can (the
/// edges are then taken as they are), and where an edge cannot be levelled ([`corner_scales`]
/// then refuses the loop).
fn levelled_edges(edges: &[IsoEdge], sides: &[Vec<SidePiece>]) -> Option<Vec<IsoEdge>> {
    let (scales, closing) = chained_scales(edges);
    // The last edge ends and the first starts at a corner of the region, not inside a side, where
    // the pieces share one point: there two patch rows meet, whose weights must agree as closely
    // as `coons` asks. (Weights written with a few digits close the loop to 1e-10, not to that.)
    let first = edges.first()?;
    let start = first.domain()[0];
    let at_corner = sides.iter().filter_map(|s| s.first()).any(|sp| sp.edge == 0 && sp.range[0] == start);
    let opening = first.end_weights()[0] * scales.first()?;
    if closes(closing) && (!at_corner || weights_agree(opening, closing)) {
        return None;
    }
    edges
        .iter()
        .map(|e| {
            let [a, b] = e.end_weights();
            if a == b { Some(e.clone()) } else { e.levelled() }
        })
        .collect()
}

impl Quilt {
    #[cfg(test)]
    fn new(edges: &[IsoEdge], loop_sides: &[Vec<SidePiece>], ring: bool, extra: &[Vec<f64>; 2], degree: usize) -> SplineResult<Quilt> {
        Quilt::laid(edges, loop_sides, ring, extra, degree, false, 0.0, &[])
    }

    /// The fill's patches over the loop's sides at degree `degree` (at least) in spaces refined
    /// by `extra` breaks (along u and v). One patch has a space each way, each holding the two
    /// sides that run that way; about a centre, the space along each spoke is the two patches'
    /// either side of it (one's along v, the other's along u), holding the spoke and the two edge
    /// halves it meets those patches beside.
    /// `align` makes one of each pair of near breaks on a single patch's opposite sides
    /// ([`aligned`]).
    #[allow(clippy::too_many_arguments)]
    fn laid(
        edges: &[IsoEdge],
        loop_sides: &[Vec<SidePiece>],
        ring: bool,
        extra: &[Vec<f64>; 2],
        degree: usize,
        align: bool,
        angle_tol: f64,
        leaves: &[Option<Vec3>],
    ) -> SplineResult<Quilt> {
        let n = loop_sides.len();
        let scales = corner_scales(edges)?;
        let whole: Vec<Curve> = loop_sides.iter().map(|side| side_curve(edges, &scales, side)).collect::<SplineResult<_>>()?;
        // About a centre each side is cut at its middle: its knots beside that are on it, to the
        // tolerance of the piece the middle is in (as [`edge_param`] has the cut).
        let halved = |(c, side): (&Curve, &Vec<SidePiece>)| {
            let tol = side.iter().find(|sp| sp.at[0] <= 0.5 && 0.5 <= sp.at[1]).map_or(BREAK_TOL, cut_tol);
            snapped_within(c, &[0.5], tol)
        };
        let whole = if ring || n <= 4 { whole } else { whole.iter().zip(loop_sides).map(halved).collect::<SplineResult<_>>()? };
        let part = |k: usize, range: [f64; 2], reverse: bool| -> SplineResult<Curve> {
            let c = whole.get(k).ok_or_else(|| SplineError::Invalid("sides".into()))?;
            piece_on_unit(c.space.degree(), c.space.knots(), &c.points, range, reverse)
        };
        if ring {
            return Quilt::ring(edges, loop_sides, &whole, extra, degree, angle_tol, leaves);
        }
        if n <= 4 {
            // One patch: the loop's sides are its sides (side 2 and 3 run back along their rows).
            let mut sides: Vec<Curve> = (0..n).map(|k| part(k, [0.0, 1.0], k >= 2)).collect::<SplineResult<_>>()?;
            if n == 3 {
                let pole = whole.first().and_then(|c| c.points.first().copied()).unwrap_or(HPoint::ZERO);
                sides.push(line(pole, pole)?);
            }
            let mut maps = vec![Vec::new(); n];
            if align {
                for (onto, side) in [(0, 2), (1, 3)] {
                    let (Some(a), Some(b)) = (sides.get(onto), sides.get(side)) else { continue };
                    let (curve, moved) = aligned(a, b)?;
                    if let Some(s) = sides.get_mut(side) {
                        *s = curve;
                    }
                    // Sides 2 and 3 run back along their loop sides.
                    if let Some(map) = maps.get_mut(side) {
                        *map = moved.iter().rev().map(|[x, y]| [1.0 - x, 1.0 - y]).collect();
                    }
                }
            }
            let (Some(s0), Some(s1), Some(s2), Some(s3)) = (sides.first(), sides.get(1), sides.get(2), sides.get(3)) else { return invalid("sides") };
            let (su, along_u) = compatible(&[s0, s2], &extra[0], degree)?;
            let (sv, along_v) = compatible(&[s3, s1], &extra[1], degree)?;
            let (Some(c0), Some(c2), Some(c3), Some(c1)) = (along_u.first(), along_u.get(1), along_v.first(), along_v.get(1)) else {
                return invalid("sides");
            };
            let patch = coons([su, sv], c0, c2, c3, c1, n == 3)?;
            // The free points numbered with the shorter direction fastest, which keeps the
            // normal equations' band narrow.
            let [cu, cv] = patch.counts();
            let mut slots = vec![None; cu * cv];
            let (inner_u, inner_v) = (cu.saturating_sub(2), cv.saturating_sub(2));
            for j in 1..cv - 1 {
                for i in 1..cu - 1 {
                    let id = if inner_u <= inner_v { (i - 1) + inner_u * (j - 1) } else { (j - 1) + inner_v * (i - 1) };
                    if let Some(s) = slots.get_mut(i + cu * j) {
                        *s = Some(id);
                    }
                }
            }
            let unknowns = inner_u * inner_v;
            let pieces = loop_sides.iter().enumerate().flat_map(|(k, side)| pieces_between(edges, side, k, [0.0, 1.0], 0, k)).collect();
            return Ok(Quilt {
                patches: vec![patch],
                slots: vec![slots],
                tied: vec![std::collections::BTreeMap::new()],
                unknowns,
                pieces,
                spokes: Vec::new(),
                inner: Vec::new(),
                layout: Layout::One,
                maps,
            });
        }
        // N patches about the centre: halves of each side, and straight spokes to start.
        let middle: Vec<HPoint> = whole.iter().map(|c| c.space.eval(&c.points, 0.5, 0)).collect::<SplineResult<_>>()?;
        let centre = middle.iter().filter_map(|h| h.project()).fold(Vec3::ZERO, |s, p| s + p) * (1.0 / n as f64);
        let mut curves: Vec<Curve> = Vec::with_capacity(3 * n);
        for k in 0..n {
            curves.push(part(k, [0.0, 0.5], false)?);
            // The second half runs up u = 0 of the next patch: from V (v = 0) back to M.
            curves.push(part(k, [0.5, 1.0], true)?);
        }
        for m in &middle {
            curves.push(line(*m, HPoint::weighted(centre, 1.0))?);
        }
        // Space k runs along spoke k: it is patch k's along v (its sides edge k − 1's second half
        // and spoke k) and patch k + 1's along u (edge k + 1's first half and spoke k), so it
        // holds those three curves' breaks only, not every edge's.
        let mut spaces: Vec<Space> = Vec::with_capacity(n);
        // Each curve carried into the space it runs in: [first half, second half] per edge, and
        // each spoke.
        let mut first_half: Vec<Option<Vec<HPoint>>> = vec![None; n];
        let mut second_half: Vec<Option<Vec<HPoint>>> = vec![None; n];
        let mut spoke_rows: Vec<Vec<HPoint>> = Vec::with_capacity(n);
        for k in 0..n {
            let (prev, next) = ((k + n - 1) % n, (k + 1) % n);
            let refs = [
                curves.get(2 * prev + 1).ok_or_else(|| SplineError::Invalid("curves".into()))?,
                curves.get(2 * next).ok_or_else(|| SplineError::Invalid("curves".into()))?,
                curves.get(2 * n + k).ok_or_else(|| SplineError::Invalid("curves".into()))?,
            ];
            let (space, mut rows) = compatible(&refs, &extra[0], degree)?;
            let spoke = rows.pop().ok_or_else(|| SplineError::Invalid("rows".into()))?;
            let first = rows.pop().ok_or_else(|| SplineError::Invalid("rows".into()))?;
            let second = rows.pop().ok_or_else(|| SplineError::Invalid("rows".into()))?;
            second_half[prev] = Some(second);
            first_half[next] = Some(first);
            spoke_rows.push(spoke);
            spaces.push(space);
        }
        let got = |v: &[Option<Vec<HPoint>>], k: usize| v.get(k).cloned().flatten().ok_or_else(|| SplineError::Invalid("rows".into()));
        let space = |k: usize| spaces.get(k).cloned().ok_or_else(|| SplineError::Invalid("spaces".into()));
        let spoke_row = |k: usize| spoke_rows.get(k).cloned().ok_or_else(|| SplineError::Invalid("rows".into()));
        let mut patches = Vec::with_capacity(n);
        for k in 0..n {
            let prev = (k + n - 1) % n;
            // Along u, space k − 1: v = 0 edge k's first half, v = 1 spoke k − 1 (from M_{k−1} to
            // C); along v, space k: u = 0 edge k − 1's second half (from V_k up to M_{k−1}),
            // u = 1 spoke k.
            patches.push(coons(
                [space(prev)?, space(k)?],
                &got(&first_half, k)?,
                &spoke_row(prev)?,
                &got(&second_half, prev)?,
                &spoke_row(k)?,
                false,
            )?);
        }
        // The spokes are shared rows: their weights the same in both patches (the Coons blends
        // agree on them), and so are their points once solved.
        // Unknowns: each spoke's points past its midpoint, the centre once, each patch's
        // interior.
        let mut unknowns = 0usize;
        let mut next = || {
            unknowns += 1;
            unknowns - 1
        };
        let centre_id = next();
        let spoke_ids: Vec<Vec<usize>> = spaces.iter().map(|sp| (1..sp.count().saturating_sub(1)).map(|_| next()).collect()).collect();
        let mut slots = Vec::with_capacity(n);
        for k in 0..n {
            let prev = (k + n - 1) % n;
            let [cu, cv] = patches.get(k).map(Patch::counts).ok_or_else(|| SplineError::Invalid("patch".into()))?;
            let mut s = vec![None; cu * cv];
            for j in 1..cv {
                for i in 1..cu {
                    let id = match (i == cu - 1, j == cv - 1) {
                        (true, true) => centre_id,
                        (true, false) => *spoke_ids.get(k).and_then(|x| x.get(j - 1)).ok_or_else(|| SplineError::Invalid("spoke".into()))?,
                        (false, true) => *spoke_ids.get(prev).and_then(|x| x.get(i - 1)).ok_or_else(|| SplineError::Invalid("spoke".into()))?,
                        (false, false) => next(),
                    };
                    if let Some(slot) = s.get_mut(i + cu * j) {
                        *slot = Some(id);
                    }
                }
            }
            slots.push(s);
        }
        let mut pieces = Vec::with_capacity(2 * n);
        let mut spokes = Vec::with_capacity(n);
        for (k, side) in loop_sides.iter().enumerate() {
            pieces.extend(pieces_between(edges, side, k, [0.0, 0.5], k, 0));
            pieces.extend(pieces_between(edges, side, k, [0.5, 1.0], (k + 1) % n, 3));
            let (edge, t) = on_side(edges, side, 0.5).ok_or_else(|| SplineError::Invalid("a side's middle".into()))?;
            // Spoke k up patch k's u = 1 (from the midpoint to the centre), back along patch
            // k + 1's v = 1; at the midpoint the edge's halves leave it at the same speed.
            spokes.push(Seam {
                a: (k, 1),
                b: ((k + 1) % n, 2),
                alpha: [0.0, characteristic(n, true)],
                beta: [1.0, 1.0],
                ends: [SpokeEnd::Loop { edge, t }, SpokeEnd::Inner(0)],
                kink_start: false,
            });
        }
        let [cu, cv] = patches.first().map(Patch::counts).ok_or_else(|| SplineError::Invalid("patch".into()))?;
        let tied = vec![std::collections::BTreeMap::new(); n];
        Ok(Quilt { patches, slots, tied, unknowns, pieces, spokes, inner: vec![(0, cu - 1, cv - 1)], layout: Layout::Centre, maps: Vec::new() })
    }

    /// The ring (module docs): on four sides `P_k → P_{k+1}` of a loop with fewer than three
    /// corners, ring patch `k` has the side along `v = 0`, spoke `r_{k+1}` (from `P_{k+1}` to the
    /// inner corner `Q_{k+1}`) up `u = 1`, the inner patch's side `i_k` (from `Q_k` to `Q_{k+1}`)
    /// along `v = 1` and spoke `r_k` down `u = 0`; the inner patch (patch 4) has the corners
    /// `Q_0 … Q_3` and `i_k` as its side `k`. Every point of the loop is on two patches' sides, so
    /// no patch has a corner where the loop runs straight on. `Q_k` starts half way from `P_k` to
    /// the centre.
    ///
    /// The spaces: one along the spokes; along ring patch `k`, its own side's (with the breaks
    /// `extra` adds); the inner patch's both ways only the breaks `extra` adds, which every ring
    /// patch's space holds. So an inner side `i_k` is a curve of the inner patch's space, its
    /// row in ring patch `k` tied to its points there ([`Quilt::tied`]: the same curve, by knot
    /// insertion), and a side's breaks stay in its own patch: in one space round the ring, the
    /// inner patch would hold every side's breaks both ways, the square of them all.
    fn ring(
        edges: &[IsoEdge],
        loop_sides: &[Vec<SidePiece>],
        whole: &[Curve],
        extra: &[Vec<f64>; 2],
        degree: usize,
        angle_tol: f64,
        leaves: &[Option<Vec3>],
    ) -> SplineResult<Quilt> {
        let bad = || SplineError::Invalid("a ring of four sides".into());
        if whole.len() != 4 || loop_sides.len() != 4 {
            return Err(bad());
        }
        let start = |k: usize| whole.get(k).and_then(|c| c.points.first().copied()).unwrap_or(HPoint::ZERO);
        let middle: Vec<Vec3> = whole
            .iter()
            .map(|c| c.space.eval(&c.points, 0.5, 0))
            .collect::<SplineResult<Vec<HPoint>>>()?
            .into_iter()
            .filter_map(HPoint::project)
            .collect();
        let centre = middle.iter().fold(Vec3::ZERO, |s, p| s + *p) * (1.0 / middle.len().max(1) as f64);
        let q: Vec<HPoint> = (0..4).map(|k| start(k).project().map_or(HPoint::ZERO, |p| HPoint::weighted(p + (centre - p) * 0.5, 1.0))).collect();
        let at = |v: &[HPoint], k: usize| v.get(k % 4).copied().unwrap_or(HPoint::ZERO);
        let radial: Vec<Curve> = (0..4).map(|k| line(start(k), at(&q, k))).collect::<SplineResult<_>>()?;
        let inner: Vec<Curve> = (0..4).map(|k| line(at(&q, k), at(&q, k + 1))).collect::<SplineResult<_>>()?;
        // One degree round the ring, so the inner patch's space is in every ring patch's.
        let degree = whole.iter().map(|c| c.space.degree()).max().unwrap_or(1).max(degree);
        // The inner space: a Bézier span refined by the breaks `extra` adds, and their mirror
        // images (the inner patch runs `i_2` and `i_3` back).
        let mut breaks_in: Vec<f64> = extra[0].iter().flat_map(|x| [*x, 1.0 - x]).filter(|x| *x > 0.0 && *x < 1.0).collect();
        breaks_in.sort_by(f64::total_cmp);
        breaks_in.dedup_by(|a, b| (*a - *b).abs() <= BREAK_TOL);
        let inner_space = Space::polynomial(degree, 0.0, 1.0)?.refined(&breaks_in)?;
        let mut ring_spaces = Vec::with_capacity(4);
        let mut side_rows = Vec::with_capacity(4);
        let mut inner_rows = Vec::with_capacity(4);
        let mut ties = Vec::with_capacity(4);
        for k in 0..4 {
            let (Some(side), Some(i_k)) = (whole.get(k), inner.get(k)) else { return Err(bad()) };
            let (space, rows) = compatible(&[side], &breaks_in, degree)?;
            side_rows.push(rows.into_iter().next().ok_or_else(bad)?);
            inner_rows.push(carried(&i_k.space, &i_k.points, &space)?);
            ties.push(embedding(&inner_space, &space)?);
            ring_spaces.push(space);
        }
        let (spoke_space, spoke_rows) = compatible(&radial.iter().collect::<Vec<_>>(), &extra[0], degree)?;
        let inner_own: Vec<Vec<HPoint>> = inner.iter().map(|c| carried(&c.space, &c.points, &inner_space)).collect::<SplineResult<_>>()?;
        let row = |v: &[Vec<HPoint>], k: usize| v.get(k).cloned().ok_or_else(bad);
        let back = |mut r: Vec<HPoint>| {
            r.reverse();
            r
        };
        let mut patches = Vec::with_capacity(5);
        for k in 0..4 {
            let space = ring_spaces.get(k).cloned().ok_or_else(bad)?;
            patches.push(coons(
                [space, spoke_space.clone()],
                &row(&side_rows, k)?,
                &row(&inner_rows, k)?,
                &row(&spoke_rows, k)?,
                &row(&spoke_rows, (k + 1) % 4)?,
                false,
            )?);
        }
        patches.push(coons(
            [inner_space.clone(), inner_space.clone()],
            &row(&inner_own, 0)?,
            &back(row(&inner_own, 2)?),
            &back(row(&inner_own, 3)?),
            &row(&inner_own, 1)?,
            false,
        )?);
        let (ci, cv) = (inner_space.count(), spoke_space.count());
        let mut unknowns = 0usize;
        let mut next = || {
            unknowns += 1;
            unknowns - 1
        };
        let q_id: Vec<usize> = (0..4).map(|_| next()).collect();
        let spoke_ids: Vec<Vec<usize>> = (0..4).map(|_| (1..cv.saturating_sub(1)).map(|_| next()).collect()).collect();
        let side_ids: Vec<Vec<usize>> = (0..4).map(|_| (1..ci.saturating_sub(1)).map(|_| next()).collect()).collect();
        // Point m (from Q_k) of the inner side i_k in the inner space, and point j (from P_k) of
        // the spoke r_k.
        let on_side = |k: usize, m: usize| -> Option<usize> {
            if m == 0 {
                q_id.get(k % 4).copied()
            } else if m + 1 == ci {
                q_id.get((k + 1) % 4).copied()
            } else {
                side_ids.get(k % 4).and_then(|s| s.get(m - 1)).copied()
            }
        };
        let on_spoke = |k: usize, j: usize| -> Option<usize> {
            if j + 1 == cv { q_id.get(k % 4).copied() } else { spoke_ids.get(k % 4).and_then(|s| s.get(j - 1)).copied() }
        };
        let mut slots = Vec::with_capacity(5);
        let mut tied = Vec::with_capacity(5);
        for k in 0..4 {
            let cu = ring_spaces.get(k).map_or(0, Space::count);
            let tie = ties.get(k).ok_or_else(bad)?;
            let mut s = vec![None; cu * cv];
            let mut t = std::collections::BTreeMap::new();
            for j in 1..cv {
                for i in 0..cu {
                    let flat = i + cu * j;
                    if j + 1 == cv {
                        // The inner side's row: its points in the inner space, carried.
                        let terms = tie
                            .get(i)
                            .ok_or_else(bad)?
                            .iter()
                            .map(|&(m, c)| on_side(k, m).map(|id| (id, c)))
                            .collect::<Option<Vec<_>>>()
                            .ok_or_else(bad)?;
                        t.insert(flat, terms);
                        continue;
                    }
                    let id = if i == 0 {
                        on_spoke(k, j)
                    } else if i + 1 == cu {
                        on_spoke(k + 1, j)
                    } else {
                        Some(next())
                    };
                    if let Some(slot) = s.get_mut(flat) {
                        *slot = Some(id.ok_or_else(bad)?);
                    }
                }
            }
            slots.push(s);
            tied.push(t);
        }
        let mut s = vec![None; ci * ci];
        for j in 0..ci {
            for i in 0..ci {
                let id = if j == 0 {
                    on_side(0, i)
                } else if i + 1 == ci {
                    on_side(1, j)
                } else if j + 1 == ci {
                    on_side(2, ci - 1 - i)
                } else if i == 0 {
                    on_side(3, ci - 1 - j)
                } else {
                    Some(next())
                };
                if let Some(slot) = s.get_mut(i + ci * j) {
                    *slot = Some(id.ok_or_else(bad)?);
                }
            }
        }
        slots.push(s);
        tied.push(std::collections::BTreeMap::new());
        let pieces = loop_sides.iter().enumerate().flat_map(|(k, side)| pieces_between(edges, side, k, [0.0, 1.0], k, 0)).collect();
        // The seams: spoke r_k between ring patches k − 1 (its u = 1) and k (its u = 0), glued at
        // P_k by what the loop's two sides there ask (their derivatives against each other, and
        // the spoke's), at Q_k by the valence-3 characteristic; side i_k between ring patch k
        // (its v = 1, from Q_{k+1} to Q_k) and the inner patch (its side k).
        let mut spokes = Vec::with_capacity(8);
        for k in 0..4 {
            let prev = (k + 3) % 4;
            let (Some(a), Some(b)) = (patches.get(prev), patches.get(k)) else { return Err(bad()) };
            let (da, db) = (a.eval(1.0, 0.0, 1, 0)?, b.eval(0.0, 0.0, 1, 0)? * -1.0);
            let l = b.eval(0.0, 0.0, 0, 1)?;
            // When neighbouring faces share a tangent plane at the spoke foot (G1/G2), the solved
            // patch leaves along their shared `leave` direction rather than along the flat Coons
            // chord `l`, so evaluate the foot gluing against that tangent-plane direction.
            let l_ref = leaves.get(k).copied().flatten().map_or(l, |dir| dir * l.len());
            let gluing = foot_gluing(da, db, l_ref, angle_tol);
            let foot = loop_sides.get(k).and_then(|s| s.first()).map(|sp| SpokeEnd::Loop { edge: sp.edge, t: sp.range[0] }).ok_or_else(bad)?;
            spokes.push(Seam {
                a: (prev, 1),
                b: (k, 3),
                alpha: [gluing.alpha, characteristic(3, true)],
                beta: [gluing.beta, 1.0],
                ends: [foot, SpokeEnd::Inner(k)],
                kink_start: gluing.kink,
            });
        }
        for k in 0..4 {
            let towards = characteristic(3, true);
            spokes.push(Seam {
                a: (k, 2),
                b: (4, k),
                alpha: [-towards, towards],
                beta: [1.0, 1.0],
                ends: [SpokeEnd::Inner((k + 1) % 4), SpokeEnd::Inner(k)],
                kink_start: false,
            });
        }
        let last = ci - 1;
        Ok(Quilt {
            patches,
            slots,
            tied,
            unknowns,
            pieces,
            spokes,
            inner: vec![(4, 0, 0), (4, last, 0), (4, last, last), (4, 0, last)],
            layout: Layout::Ring,
            maps: Vec::new(),
        })
    }

    /// Most free control points one solve takes, one patch or several about a centre.
    fn most_unknowns(shared: bool) -> usize {
        let _ = shared;
        MAX_BANDED_POINTS
    }

    /// Write the unknowns' values into every patch that holds them, and the tied points.
    fn set(&mut self, values: &[Vec3]) {
        for (patch, slots) in self.patches.iter_mut().zip(&self.slots) {
            for (p, s) in patch.net.iter_mut().zip(slots) {
                if let Some(v) = s.and_then(|s| values.get(s)) {
                    *p = *v;
                }
            }
        }
        for (patch, tied) in self.patches.iter_mut().zip(&self.tied) {
            for (&flat, terms) in tied {
                if let Some(p) = patch.net.get_mut(flat) {
                    *p = terms.iter().fold(Vec3::ZERO, |sum, &(id, c)| sum + values.get(id).copied().unwrap_or(Vec3::ZERO) * c);
                }
            }
        }
    }

    /// Every unknown's value, as the patches hold it.
    fn values(&self) -> Vec<Vec3> {
        let mut out = vec![Vec3::ZERO; self.unknowns];
        for (patch, slots) in self.patches.iter().zip(&self.slots) {
            for (p, s) in patch.net.iter().zip(slots) {
                if let Some(v) = s.and_then(|s| out.get_mut(s)) {
                    *v = *p;
                }
            }
        }
        out
    }

    /// The unknowns control point `flat` of patch `p` is, with their coefficients: one for a
    /// free point, the sum a tied point is, `None` where the loop holds it.
    fn terms(&self, p: usize, flat: usize) -> Option<Unknowns<'_>> {
        match self.slots.get(p).and_then(|s| s.get(flat)).copied().flatten() {
            Some(id) => Some(Unknowns::Free([(id, 1.0)])),
            None => self.tied.get(p).and_then(|t| t.get(&flat)).map(|t| Unknowns::Tied(t)),
        }
    }
}

/// The unknowns a control point is, with their coefficients ([`Quilt::terms`]): read as a slice,
/// and never a list of its own, since the normal equations ask twice for every entry they add.
enum Unknowns<'a> {
    Free([(usize, f64); 1]),
    Tied(&'a [(usize, f64)]),
}

impl std::ops::Deref for Unknowns<'_> {
    type Target = [(usize, f64)];
    fn deref(&self) -> &Self::Target {
        match self {
            Self::Free(one) => one,
            Self::Tied(sum) => sum,
        }
    }
}

/// The bilinearly blended Coons patch of homogeneous sides: `c0`, `c1` along u at v = 0 and 1,
/// `d0`, `d1` along v at u = 0 and 1, all running with their parameter. Points and weights are
/// blended alike, so the boundary rows are the sides' own and the weights inside are the blend
/// of theirs (refused where one is not positive).
fn coons(spaces: [Space; 2], c0: &[HPoint], c1: &[HPoint], d0: &[HPoint], d1: &[HPoint], pole: bool) -> SplineResult<Patch> {
    let sides = [c0, c1, d0, d1].map(|row| row.iter().map(|p| [p.x, p.y, p.z, p.w]).collect::<Vec<_>>());
    let [c0, c1, d0, d1] = &sides;
    let net = solidcore_nurbs::form_fill::coons([spaces[0].degree(), spaces[1].degree()], [spaces[0].knots(), spaces[1].knots()], [c0, c1, d0, d1])
        .map_err(|e| SplineError::Unsupported(e.to_string()))?;
    let basis = solidcore_nurbs::form_fill::basis::TensorBasis::new(
        [spaces[0].degree(), spaces[1].degree()],
        [spaces[0].knots().to_vec(), spaces[1].knots().to_vec()],
        net.weights,
    )
    .map_err(|e| SplineError::Invalid(e.to_string()))?;
    let points = net.points.into_iter().map(|[x, y, z]| Vec3::new(x, y, z)).collect();
    Ok(Patch { spaces, net: points, basis, rational: net.rational, pole })
}
/// One condition row: `Σ along·P = value` over its terms' control points, and its weight.
#[derive(Clone)]
struct Row {
    terms: Vec<Term>,
    value: f64,
    weight: f64,
}

/// A control point `(i, j)` of patch `patch` in a row, its coefficient a vector (dotted with
/// the point).
#[derive(Clone, Copy)]
struct Term {
    patch: usize,
    i: usize,
    j: usize,
    along: Vec3,
}

/// The terms of a patch's derivative coefficients `(i, j, c)` taken along `dir`.
fn along(patch: usize, coefficients: &[(usize, usize, f64)], dir: Vec3) -> Vec<Term> {
    coefficients.iter().map(|&(i, j, c)| Term { patch, i, j, along: dir * c }).collect()
}

/// The three rows `Σ terms·P = value` on each coordinate.
fn on_each_axis(rows: &mut Vec<Row>, patch_terms: &[(usize, Vec<(usize, usize, f64)>)], value: Vec3, weight: f64) {
    for (axis, v) in [(Vec3::X, value.x), (Vec3::Y, value.y), (Vec3::Z, value.z)] {
        let terms = patch_terms.iter().flat_map(|(p, c)| along(*p, c, axis)).collect();
        rows.push(Row { terms, value: v, weight });
    }
}

/// A station of a loop edge: its patch, side and fraction there, its condition, whether it is
/// held to the angle tolerance, whether it is clear of the loop's corners (its curvature and
/// curvature change are reported), and how fast the fill should leave there.
struct Station {
    patch: usize,
    side: usize,
    t: f64,
    across: Across,
    /// The continuity order asked here: the neighbour's, or less near a corner whose neighbours
    /// do not agree to it ([`Asked`]): G1 and orders up to `full` at their full weight, those above
    /// it up to `order` at `fade` of it.
    order: usize,
    full: usize,
    fade: f64,
    /// How far (radians) the edge itself leans out of the neighbour's tangent plane here: the
    /// fill holds the edge, so its normal can come no nearer the neighbour's than that.
    tilt: f64,
    held: bool,
    clear: bool,
    /// The weak rows' target for the cross derivative `c′` ([`stations`]): `w·c′ = speed`,
    /// `t·c′ = slide`.
    speed: f64,
    slide: f64,
}

impl Station {
    /// The continuity order its conditions ask: 0 at incompatible corners, else G1 … G4.
    fn order(&self) -> usize {
        self.order
    }
}

/// What a station asks, by how near it is to corners whose neighbours agree to less (see
/// [`corner_orders`]): within [`CLASH_SHARE`] of such a corner the orders above the corner's
/// agreement are not asked, and over the next [`CLASH_SHARE`] those of two and up come back
/// smoothly (`fade` from 0 to 1, a smoothstep), so the fill is not strained where they start;
/// where the corner's tangent planes disagree the station is not held to the angle tolerance,
/// and G1 is not asked there. G1 comes back whole where the station is held again.
struct Asked {
    asked: usize,
    full: usize,
    fade: f64,
    held: bool,
}

impl Asked {
    /// For a station asking `asked`, at fraction `distance` of its side from each of the side's
    /// two corners, whose neighbours agree to `agreement` (`None`: no cap).
    fn near(asked: usize, ends: [(Option<usize>, f64); 2]) -> Asked {
        let mut a = Asked { asked, full: asked, fade: 1.0, held: true };
        for (agreement, distance) in ends {
            let Some(agreed) = agreement.filter(|g| *g < asked) else { continue };
            if distance >= 2.0 * CLASH_SHARE {
                continue;
            }
            a.full = a.full.min(agreed);
            let x = ((distance - CLASH_SHARE) / CLASH_SHARE).clamp(0.0, 1.0);
            a.fade = a.fade.min(x * x * (3.0 - 2.0 * x));
            if agreed == 0 && distance < CLASH_SHARE {
                a.held = false;
            }
        }
        a
    }

    /// The highest order asked at all. A station held to the angle tolerance is asked G1 at
    /// least, even where the fade is 0: just at [`CLASH_SHARE`] from a corner whose tangent
    /// planes disagree it is held again, though no order above the corner's comes back yet.
    fn order(&self) -> usize {
        let order = if self.fade > 0.0 { self.asked } else { self.full };
        if self.held && self.asked >= 1 { order.max(1) } else { order }
    }
}

/// The derivatives `[c′, c″, …, c⁽ⁿ⁾]` (n = `order`) of the linkage curve `c` leaving a station
/// across its edge into the patch: the iso-parameter curve, σ growing into the patch.
fn linkage(patch: &Patch, s: &Station, order: usize) -> SplineResult<Vec<Vec3>> {
    let (uv, (du, dv, sign)) = station_on(s.side, s.t);
    (1..=order).map(|k| Ok(patch.eval(uv[0], uv[1], k * du, k * dv)? * sign.det_powi(k as i32))).collect()
}

/// What orders 2 … n ask of `n·c⁽ᵏ⁾` at a station ([`crate::linkage::Jet::targets`]), read
/// from the linkage curve's last derivatives `c` (element k − 2 is order k's); empty for G1.
fn targets(s: &Station, c: &[Vec3]) -> Vec<f64> {
    let Some(jet) = s.across.jet else { return Vec::new() };
    let (t, w) = (s.across.normal.cross(s.across.leave), s.across.leave);
    let x: Vec<[f64; 2]> = c.iter().map(|d| [d.dot(t), d.dot(w)]).collect();
    let mut out = jet.targets(&x).unwrap_or_default();
    out.truncate(s.order().saturating_sub(1));
    out
}

/// To what order the neighbours agree at each corner of the region (`[k]`: where side `k`
/// starts), from their conditions at its two edges' ends ([`corner_agreement`]); no cap
/// (`usize::MAX`) where either edge asks only G0, unless `at_edges`: then a corner between a G0
/// edge and a neighbour's is capped by what the G0 edge allows there ([`edge_agreement`]), and
/// `at_edges` counts the corners so capped. Also returns the shared unit `leave` direction
/// at each corner where both neighbours share a tangent plane (`agreed >= 1`), so a ring spoke
/// foot on a G1/G2 boundary evaluates its gluing in that tangent plane.
fn corner_orders(
    edges: &[IsoEdge],
    sides: &[Vec<SidePiece>],
    across: &mut dyn FnMut(usize, &[f64]) -> Result<Vec<Option<Across>>, String>,
    size: f64,
    angle_tol: f64,
    mut at_edges: Option<&mut usize>,
) -> SplineResult<(Vec<usize>, Vec<Option<Vec3>>)> {
    let n = sides.len();
    let mut out = vec![usize::MAX; n];
    let mut leaves = vec![None; n];
    for (k, (slot, leave)) in out.iter_mut().zip(&mut leaves).enumerate() {
        // The corner where side k starts: the end of the side before's last edge, the start of
        // its own first.
        let (Some(last), Some(first)) = (sides.get((k + n - 1) % n).and_then(|s| s.last()), sides.get(k).and_then(|s| s.first())) else { continue };
        let (prev, k) = (last.edge, first.edge);
        let (Some(ea), Some(eb)) = (edges.get(prev), edges.get(k)) else { continue };
        let (end, start) = (last.range[1], first.range[0]);
        let before = across(prev, &[end]).map_err(SplineError::Invalid)?.into_iter().next().flatten();
        let after = across(k, &[start]).map_err(SplineError::Invalid)?.into_iter().next().flatten();
        match (before, after) {
            (Some(x), Some(y)) => {
                if let (Some(d0), Some(d1)) = (ea.tangent(end), eb.tangent(start)) {
                    let agreed = corner_agreement(&x, &y, [d0, d1], size, angle_tol);
                    *slot = agreed;
                    if agreed >= 1 {
                        *leave = cad_geom::vector::unit((x.leave + y.leave).into()).map(Vec3::from);
                    }
                }
            }
            (Some(x), None) if at_edges.is_some() => *slot = edge_agreement(&x, eb, start, size, angle_tol),
            (None, Some(y)) if at_edges.is_some() => *slot = edge_agreement(&y, ea, end, size, angle_tol),
            (Some(_) | None, None) | (None, Some(_)) => {}
        }
        // Only a G0 edge's cap is counted: two neighbours that disagree are the plain fill's too.
        if *slot != usize::MAX
            && (before.is_none() || after.is_none())
            && let Some(capped) = at_edges.as_deref_mut()
        {
            *capped += 1;
        }
    }
    Ok((out, leaves))
}

/// To what order the neighbour `beside` one edge of a corner agrees with the other edge, asked
/// only G0, at its parameter `t` there. A surface G2 to the neighbour has the neighbour's second
/// form at the corner, so a curve on it leaving along the unit tangent `d` has the normal
/// curvature `n·κ = H₂(d, d)` (Meusnier): where the G0 edge's own curvature `κ` differs, once
/// carried over half the loop's `size` ([`turn`]), no surface holding that edge is G2 there, and
/// the answer is 1 (solidcore's [`RingEdge::curvature_beside`] measures both). No cap (`usize::MAX`) where they agree, the neighbour asks G1 only, or the
/// edge leaves the neighbour's tangent plane.
fn edge_agreement(beside: &Across, edge: &IsoEdge, t: f64, size: f64, angle_tol: f64) -> usize {
    let Some(jet) = beside.jet else { return usize::MAX };
    let points = edge.ring_points();
    let ring = RingEdge { degree: edge.degree, knots: &edge.knots, points: &points };
    match ring.curvature_beside(t, &jet, beside.normal, beside.leave) {
        Some(at) if at.out_of_plane <= angle_tol.det_sin() && turn(at.excess, 2, size) > angle_tol => 1,
        Some(_) | None => usize::MAX,
    }
}

/// To what order the neighbours `before` and `after` the loop's corner agree there (where no
/// surface can meet both with more): 0 when no surface can be within `angle_tol` of both
/// tangent planes there, or (with both neighbours' jets) their twists between the two edges
/// differ (at a corner the fill's normal is the loop's own, `d₀ × d₁` of the
/// edges' tangents `directions`, so each neighbour's must be within the tolerance of it; at a
/// corner where the loop runs straight on, the two must be within twice the tolerance of each
/// other); else the highest order k up to both jets' such that their forms `H_2 … H_k` agree
/// along the two tangents once carried over half the loop's `size` ([`turn`]), as the fill's
/// own jumps are held. A corner whose neighbours agree to the order asked caps nothing.
pub fn corner_agreement(before: &Across, after: &Across, directions: [Vec3; 2], size: f64, angle_tol: f64) -> usize {
    let cos = before.normal.dot(after.normal);
    let tangent = match directions[0].cross(directions[1]).normalized() {
        Some(corner) if directions[0].dot(directions[1]) < (2.0 * angle_tol).det_cos() => {
            [before.normal, after.normal].iter().all(|n| n.dot(corner).abs() >= angle_tol.det_cos())
        }
        _ => cos.abs() >= (2.0 * angle_tol).det_cos(),
    };
    if !tangent {
        return 0;
    }
    let (Some(a), Some(b)) = (before.jet, after.jet) else { return 1 };
    // Heights along each one's own normal; along the other's they change sign with the order.
    let sign = cos.signum();
    let form = |x: &Across, jet: &crate::linkage::Jet, m: usize, d: Vec3| {
        let (t, w) = (x.normal.cross(x.leave), x.leave);
        jet.form(m, [d.dot(t), d.dot(w)])
    };
    // G1 along both edges fixes the fill's twist `n·S_uv` at the corner twice, from each
    // neighbour's second form between the two edges' directions, `H₂(d₀, d₁)`
    // (`(H₂(d₀ + d₁) − H₂(d₀ − d₁)) / 4`): where those differ, not even G1 holds there.
    let [d0, d1] = directions;
    let twist = |x: &Across, jet: &crate::linkage::Jet| Some(0.25 * (form(x, jet, 2, d0 + d1)? - form(x, jet, 2, d0 - d1)?));
    match (twist(before, &a), twist(after, &b)) {
        (Some(x), Some(y)) if turn((x - sign * y).abs(), 2, size) <= angle_tol => {}
        _ => return 0,
    }
    let mut agreed = 1;
    for m in 2..=a.order.min(b.order) {
        let same = directions.iter().all(|d| match (form(before, &a, m, *d), form(after, &b, m, *d)) {
            (Some(x), Some(y)) => turn((x - sign * y).abs(), m, size) <= angle_tol,
            _ => false,
        });
        if !same {
            return agreed;
        }
        agreed = m;
    }
    agreed
}

/// Fill the loop `edges` (one to [`MAX_ISO_EDGES`], each ending where the next starts) with
/// patches on them (module docs). `across(k, ts)` gives the neighbour's conditions at the
/// parameters `ts` of edge `k` (its own parameter; `None`: G0 there). Where the neighbours at a
/// corner agree to a lower order than asked ([`corner_orders`]), the stations within
/// [`CLASH_SHARE`] of it ask no more than that (at least G1), and where their tangent planes
/// disagree they are not held to the angle tolerance either: no surface can meet both better.
pub fn iso_fill(
    edges: &[IsoEdge],
    across: &mut dyn FnMut(usize, &[f64]) -> Result<Vec<Option<Across>>, String>,
    spec: &IsoSpec,
) -> SplineResult<IsoFill> {
    iso_fill_until(edges, across, spec, &|| false)?.ok_or_else(|| SplineError::Invalid("the fill was stopped".into()))
}

/// Like [`iso_fill`], stopping early and returning `None` once `stop()` turns true (and stays so): it
/// is asked before and after each space's solve, and between the rounds of one.
pub fn iso_fill_until(
    edges: &[IsoEdge],
    across: &mut dyn FnMut(usize, &[f64]) -> Result<Vec<Option<Across>>, String>,
    spec: &IsoSpec,
    stop: Stop,
) -> SplineResult<Option<IsoFill>> {
    filled(edges, across, spec, stop, None)
}

/// [`iso_fill_until`], also asking no more than G1 near a corner where an edge asked only G0 curves
/// otherwise than the neighbour beside the other edge does: no surface is G2
/// there, and asked to be, the fit folds its control net along the G0 edge (#38006). Changes the
/// fill of a loop with such a corner, so it is the second try where [`iso_fill_until`]'s is refused.
pub fn iso_fill_at_edges(
    edges: &[IsoEdge],
    across: &mut dyn FnMut(usize, &[f64]) -> Result<Vec<Option<Across>>, String>,
    spec: &IsoSpec,
    stop: Stop,
) -> SplineResult<Option<IsoFill>> {
    let mut corners = 0;
    let mut fill = filled(edges, across, spec, stop, Some(&mut corners))?;
    if let Some(fill) = &mut fill {
        fill.achieved.edge_corners = corners;
    }
    Ok(fill)
}

/// [`iso_fill_until`], or with `at_edges` [`iso_fill_at_edges`], which counts there the corners it
/// capped.
fn filled(
    edges: &[IsoEdge],
    across: &mut dyn FnMut(usize, &[f64]) -> Result<Vec<Option<Across>>, String>,
    spec: &IsoSpec,
    stop: Stop,
    at_edges: Option<&mut usize>,
) -> SplineResult<Option<IsoFill>> {
    let n = edges.len();
    if !(1..=MAX_ISO_EDGES).contains(&n) {
        return Err(SplineError::Unsupported(format!("a patch on a loop of {n} edges (one to {MAX_ISO_EDGES})")));
    }
    if !(spec.tol.is_finite() && spec.tol > 0.0 && spec.angle_tol.is_finite() && spec.angle_tol > 0.0) {
        return invalid("tolerances must be positive");
    }
    if !(crate::fill::MIN_CROWN..=crate::fill::MAX_CROWN).contains(&spec.crown) {
        return invalid("a crown must be between -0.9 and 3");
    }
    if spec.points.len() > crate::fill_general::MAX_FILL_POINTS || spec.points.iter().any(|p| !p.is_finite()) {
        return invalid("too many points, or a point that is not finite");
    }
    for (k, e) in edges.iter().enumerate() {
        let p = e.degree;
        if p == 0 || p > MAX_SPLINE_DEGREE || e.points.len() <= p || e.knots.len() != e.points.len() + p + 1 {
            return invalid(format!("edge {k}'s degree, knots and control points do not fit"));
        }
        check_knots(&e.knots)?;
        let [a, b] = e.domain();
        if !(a < b) || e.points.iter().any(|q| !q.is_finite()) {
            return invalid(format!("edge {k} has an empty domain or a control point that is not finite"));
        }
        if let Some(w) = &e.weights
            && (w.len() != e.points.len() || w.iter().any(|x| !(x.is_finite() && *x > 0.0)))
        {
            return invalid(format!("edge {k}'s weights must be positive, one per control point"));
        }
    }
    let mut all = edges.iter().flat_map(|e| e.points.iter().copied());
    let first = all.next().ok_or_else(|| SplineError::Invalid("an edge has no control points".into()))?;
    let (lo, hi) = all.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p)));
    let size = lo.dist(hi);
    for k in 0..n {
        let end = edges.get(k).and_then(|e| e.points.last()).copied().unwrap_or(Vec3::ZERO);
        let next = edges.get((k + 1) % n).and_then(|e| e.points.first()).copied().unwrap_or(Vec3::ZERO);
        if end.dist(next) > 1e-9 * size.max(1.0) {
            return invalid(format!("edge {k} does not end where edge {} starts", (k + 1) % n));
        }
    }
    // The highest continuity asked anywhere, from the conditions at each edge's middle (an
    // edge's continuity is one along it).
    let mut order = 0usize;
    for k in 0..n {
        let Some(e) = edges.get(k) else { continue };
        let found = across(k, &[e.middle()]).map_err(SplineError::Invalid)?;
        for c in found.into_iter().flatten() {
            order = order.max(c.jet.map_or(1, |j| j.order));
        }
    }
    if order > MAX_CONTINUITY {
        return invalid(format!("a patch's continuity is at most G{MAX_CONTINUITY}"));
    }
    // A linear patch has no free interior until it is refined, but its new C0 knots
    // are constrained tangent below. A tangent-continuous piecewise-linear field is
    // still globally bilinear, so it cannot follow any off-surface guide. Quadratics
    // allow a smooth interior without changing the exact boundary rows.
    let degree = (order + 1).max(if spec.points.is_empty() { 1 } else { 2 }).max(spec.least_degree).min(MAX_SPLINE_DEGREE);
    if !(spec.corner_turn.is_finite() && spec.corner_turn >= 0.0) {
        return invalid("the corner turn must be a finite angle");
    }
    let (sides, cornered) = loop_sides(edges, spec.corner_turn);
    if !cornered && sides.len() != 4 {
        return Err(SplineError::Unsupported(format!(
            "a patch on a loop of {} edges with fewer than three corners (such a loop is filled in four pieces)",
            sides.len()
        )));
    }
    let (corners, leaves) = corner_orders(edges, &sides, &mut *across, size, spec.angle_tol, at_edges)?;
    // The same curves at the same parameters, so the sides and the conditions stand.
    let levelled = levelled_edges(edges, &sides);
    let edges = levelled.as_deref().unwrap_or(edges);
    // The fill, its spaces refined until it holds what it must; `align` as in [`Quilt::laid`],
    // `heavier` as in [`solve`]: above one, the spaces are not refined.
    let only_folds = std::cell::Cell::new(false);
    let mut attempt = |align: bool, heavier: f64| -> SplineResult<Option<IsoFill>> {
        let mut extra: [Vec<f64>; 2] = [Vec::new(), Vec::new()];
        let mut spans = [1usize; 2];
        loop {
            if stop() {
                return Ok(None);
            }
            let quilt = Quilt::laid(edges, &sides, !cornered, &extra, degree, align, spec.angle_tol, &leaves)?;
            if align && quilt.maps.iter().all(Vec::is_empty) {
                return invalid("no near breaks to make one");
            }
            let stations = stations(edges, &quilt, &mut *across, &corners)?;
            let spaces = quilt.patches.first().map(|p| p.spaces.clone()).ok_or_else(|| SplineError::Invalid("no patch".into()))?;
            let shared = !quilt.spokes.is_empty();
            // Rows enough for the conditions from opposite sides not to share control points, in
            // every patch, and for any out-of-plane kink foot's fixed boundary row `N_0` to vanish
            // identically before the seam G1 stations start at `CLASH_SHARE`.
            let fewest = |d: usize| quilt.patches.iter().filter_map(|p| p.spaces.get(d).map(Space::count)).min().unwrap_or(0);
            let kink_cramped = quilt.spokes.iter().any(|s| {
                s.kink_start
                    && quilt
                        .patches
                        .get(s.a.0)
                        .and_then(|p| p.spaces.get(s.a.1 % 2))
                        .is_some_and(|sp| breaks(sp).get(1).copied().unwrap_or(1.0) > CLASH_SHARE)
            });
            let cramped = [fewest(0), fewest(1)].map(|c| c < 2 * (order + 1) || kink_cramped);
            if cramped.iter().any(|c| *c) && refinable(&spans, cramped, shared, quilt.unknowns) {
                halve(&mut extra, &mut spans, &spaces, cramped, shared);
                continue;
            }
            let (quilt, report, along) = solve(quilt, &stations, spec, heavier, stop)?;
            if stop() {
                return Ok(None);
            }
            let folded = quilt.patches.iter().any(folds);
            let mut wanted = along.missing(order, size, spec.angle_tol);
            if folded || report.point_deviation > spec.tol {
                wanted = [true; 2];
            }
            // The tangent plane, the points and an unfolded fill are what a patch must have; the
            // orders above G1 are held as tightly as the finest space allows, and reported.
            let must = !folded && report.point_deviation <= spec.tol && along.angle.iter().all(|a| *a <= spec.angle_tol);
            let refine = refinable(&spans, wanted, shared, quilt.unknowns);
            if !wanted.iter().any(|w| *w) || (must && !refine) {
                let unknowns = quilt.unknowns;
                let quilt = match crowned(quilt, &stations, spec, size) {
                    // Finer spaces have rows for the crown on both sides of every break.
                    Err(SplineError::Unsupported(_)) if spec.crease_free && refinable(&spans, [true; 2], shared, unknowns) => {
                        halve(&mut extra, &mut spans, &spaces, [true; 2], shared);
                        continue;
                    }
                    made => made?,
                };
                let report = if spec.crown == 0.0 {
                    report
                } else {
                    let located: Vec<_> = spec.points.iter().map(|point| nearest(&quilt, *point)).collect();
                    let count = quilt.patches.iter().map(|patch| station_count(&patch.spaces[0])).max().unwrap_or(0);
                    let (report, _) = measure(&quilt, &stations, spec.points, &located, count)?;
                    if report.point_deviation > spec.tol {
                        return invalid("the crowned fill does not meet the guide tolerance");
                    }
                    report
                };
                return finished(quilt, report).map(Some);
            }
            if !refine || heavier > 1.0 {
                only_folds.set(folded && report.point_deviation <= spec.tol && along.angle.iter().all(|a| *a <= spec.angle_tol));
                let jumps =
                    report.jumps.get(2..=order).filter(|_| order >= 2).map(|j| format!(", jumps of orders 2 to {order} {j:?}")).unwrap_or_default();
                let folded = if folded { ", and it folds" } else { "" };
                return Err(SplineError::Unsupported(format!(
                    "a patch on these edges within the tolerances: normals within {:.4}° of the neighbours' beyond the edges' own lean{jumps}, points within {:.2e}{folded}",
                    report.normal_excess.to_degrees(),
                    report.point_deviation
                )));
            }
            halve(&mut extra, &mut spans, &spaces, wanted, shared);
        }
    };
    // Near breaks are kept while the fit works with them: making them one changes the fill.
    let first = match attempt(false, 1.0) {
        Err(first) => first,
        made => return made,
    };
    let folds_only = only_folds.get();
    if cornered
        && sides.len() <= 4
        && let Ok(made) = attempt(true, 1.0)
    {
        return Ok(made);
    }
    // A fill that folds and misses nothing else may be rounding's work, not the loop's: the same
    // edges moved by a rounding error then fill. A heavier fairing settles it on the coarsest
    // space, and what the fill must hold is checked as before.
    let [heavier, _] = HEAVIER_FAIRING;
    if folds_only && let Ok(made) = attempt(false, heavier) {
        return Ok(made);
    }
    // No space is fine enough for bilinear patches about a centre: quadratic ones can be smooth
    // across the spokes on a coarse one.
    if degree == 1 && edges.iter().all(|e| e.degree == 1) && cornered && sides.len() > 4 {
        return iso_fill_until(edges, across, &IsoSpec { least_degree: 2, ..*spec }, stop);
    }
    Err(first)
}

/// Whether the spans may be halved in the `wanted` directions (both when the patches share one
/// space, about a centre): within [`MAX_ISO_SPANS`] each way, and the free points, doubling for
/// each direction, within what one solve takes ([`Quilt::most_unknowns`]).
fn refinable(spans: &[usize; 2], wanted: [bool; 2], shared: bool, unknowns: usize) -> bool {
    let wanted = if shared { [true; 2] } else { wanted };
    let grows = wanted.iter().filter(|w| **w).count() as u32;
    let spans_ok = spans.iter().zip(wanted).all(|(s, w)| !w || s * 2 <= MAX_ISO_SPANS);
    spans_ok && unknowns.saturating_mul(2usize.pow(grows)) <= Quilt::most_unknowns(shared)
}

/// Halve every span of the spaces in the `wanted` directions: the breaks that do it added to
/// `extra`. About a centre, every spoke's space takes the middles of a uniform grid as fine as
/// the refinement has reached.
fn halve(extra: &mut [Vec<f64>; 2], spans: &mut [usize; 2], spaces: &[Space; 2], wanted: [bool; 2], shared: bool) {
    if shared {
        // Each spoke's space has the breaks of its own sides: every one of them gets the same
        // further breaks, the middles of the uniform grid at the level reached so far.
        let n = spans[0];
        extra[0].extend((0..n).map(|i| (2 * i + 1) as f64 / (2 * n) as f64));
        spans[0] *= 2;
        spans[1] *= 2;
        return;
    }
    for (((e, n), s), w) in extra.iter_mut().zip(spans.iter_mut()).zip(spaces).zip(wanted) {
        if w {
            e.extend(breaks(s).windows(2).map(|w| 0.5 * (w[0] + w[1])));
            *n *= 2;
        }
    }
}

/// Whether every jump of order 2 … `order` is within the angle tolerance once carried into the
/// fill: by Taylor's theorem a jump `j` of order k (1/lengthᵏ⁻¹) turns the normal by
/// `j·dᵏ⁻¹/(k − 1)!` at a distance `d` from the edge, and no point of the fill is farther from
/// the loop than half its `size`. So each order is held as tightly as the tangent plane is.
pub fn within_order(jumps: &[f64; MAX_CONTINUITY + 1], order: usize, size: f64, angle_tol: f64) -> bool {
    (2..=order).all(|k| jumps.get(k).is_some_and(|j| turn(*j, k, size) <= angle_tol))
}

/// How far (radians) a jump `jump` of order `k` turns the normal over half of `size`
/// ([`within_order`]).
pub fn turn(jump: f64, k: usize, size: f64) -> f64 {
    let factorial: f64 = (1..k).map(|i| i as f64).product();
    jump * (0.5 * size).det_powi(k as i32 - 1) / factorial
}

/// The patches, their sides and the spokes.
fn finished(quilt: Quilt, achieved: Achieved) -> SplineResult<IsoFill> {
    let n = quilt.patches.len();
    let mut patches = Vec::with_capacity(n);
    for (k, patch) in quilt.patches.iter().enumerate() {
        // Each side with where it starts round the patch: its side of the square, and how far
        // along it.
        let mut sides: Vec<((usize, f64), IsoSide)> = Vec::with_capacity(4);
        for pc in quilt.pieces.iter().filter(|pc| pc.patch == k) {
            let [a, b] = side_uv(pc.side);
            let lerp = |x: f64| [a[0] + (b[0] - a[0]) * x, a[1] + (b[1] - a[1]) * x];
            let [from, to] = pc.piece.range;
            // The moved breaks' map bends inside the piece at each of the side's breaks.
            let [g0, g1] = pc.along;
            let via = quilt
                .maps
                .get(pc.side_of)
                .into_iter()
                .flatten()
                .filter(|[g, _]| *g > g0 && *g < g1)
                .map(|&[g, at]| (pc.param((g - g0) / (g1 - g0)), lerp(at)))
                .collect();
            let uv = [lerp(quilt.along(pc, 0.0)), lerp(quilt.along(pc, 1.0))];
            sides.push(((pc.side, pc.along[0]), IsoSide::Edge { edge: pc.piece.edge, from, to, uv, via }));
        }
        for (i, seam) in quilt.spokes.iter().enumerate() {
            if seam.a.0 == k {
                sides.push(((seam.a.1, 0.0), IsoSide::Spoke { spoke: i, forward: true, uv: side_uv(seam.a.1) }));
            }
            if seam.b.0 == k {
                sides.push(((seam.b.1, 0.0), IsoSide::Spoke { spoke: i, forward: false, uv: side_uv(seam.b.1) }));
            }
        }
        // The loop's order round the patch.
        sides.sort_by(|a, b| a.0.0.cmp(&b.0.0).then(a.0.1.total_cmp(&b.0.1)));
        patches.push(IsoPatch { surface: patch.surface()?, sides: sides.into_iter().map(|(_, s)| s).collect() });
    }
    let spokes = quilt.spokes.iter().map(|seam| boundary_row(&quilt, seam.a)).collect::<SplineResult<_>>()?;
    let inner = quilt.inner.iter().map(|&(p, i, j)| quilt.patches.get(p).map(|x| x.at(i, j)).unwrap_or(Vec3::ZERO)).collect();
    Ok(IsoFill { patches, spokes, ends: quilt.spokes.iter().map(|s| s.ends).collect(), inner, achieved })
}

/// The boundary row of side `s` of patch `p` as a curve in the side's running direction. (Run
/// back, `1 − k` keeps the ends 0 and 1 and equal knots equal, and no two breaks of a patch's
/// space are within a rounding of each other: [`compatible`].)
fn boundary_row(quilt: &Quilt, (p, s): (usize, usize)) -> SplineResult<IsoEdge> {
    let patch = quilt.patches.get(p).ok_or_else(|| SplineError::Invalid("patch".into()))?;
    let [cu, cv] = patch.counts();
    let space = patch.spaces.get(s % 2).ok_or_else(|| SplineError::Invalid("space".into()))?;
    let cells: Vec<(usize, usize)> = match s {
        0 => (0..cu).map(|i| (i, 0)).collect(),
        1 => (0..cv).map(|j| (cu - 1, j)).collect(),
        2 => (0..cu).rev().map(|i| (i, cv - 1)).collect(),
        _ => (0..cv).rev().map(|j| (0, j)).collect(),
    };
    let mut knots = space.knots().to_vec();
    if s >= 2 {
        knots = knots.iter().rev().map(|k| 1.0 - k).collect();
    }
    let weights = patch.rational.then(|| cells.iter().map(|&(i, j)| patch.weight(i, j)).collect());
    Ok(IsoEdge { degree: space.degree(), knots, points: cells.iter().map(|&(i, j)| patch.at(i, j)).collect(), weights })
}

/// Stations along a side: [`STATIONS_PER_SPAN`] a span and [`STATIONS_PER_POINT`] per control
/// point of a row (each order of continuity holds one row of them, so the stations must outnumber
/// a row's points well for the conditions to hold between them too), at least [`MIN_STATIONS`].
fn station_count(space: &Space) -> usize {
    (breaks(space).len().saturating_sub(1) * STATIONS_PER_SPAN).max(STATIONS_PER_POINT * space.count()).max(MIN_STATIONS)
}

/// The stations of every loop edge with a condition: enough of them for the space's spans.
fn stations(
    edges: &[IsoEdge],
    quilt: &Quilt,
    across: &mut dyn FnMut(usize, &[f64]) -> Result<Vec<Option<Across>>, String>,
    corners: &[usize],
) -> SplineResult<Vec<Station>> {
    let n = corners.len();
    let mut out = Vec::new();
    for pc in &quilt.pieces {
        let (k, patch, side) = (pc.piece.edge, pc.patch, pc.side);
        // The space the side runs in: u for sides 0 and 2, v for 1 and 3.
        let Some(space) = quilt.patches.get(patch).and_then(|p| p.spaces.get(side % 2)) else { continue };
        // As many as the side's space asks, for the piece's share of the side.
        let count = ((station_count(space) as f64) * (pc.along[1] - pc.along[0])).ceil().max(2.0) as usize;
        // Stations inside the piece (its corners are its neighbours' corners); every side runs
        // the loop's way round its patch, as the edge does.
        let xs: Vec<f64> = (0..count).map(|i| (i as f64 + 0.5) / count as f64).collect();
        let params: Vec<f64> = xs.iter().map(|x| pc.param(*x)).collect();
        let found = across(k, &params).map_err(SplineError::Invalid)?;
        let Some(p) = quilt.patches.get(patch) else { continue };
        for ((&x, &param), c) in xs.iter().zip(&params).zip(found) {
            let Some(c) = c else { continue };
            // Along the patch's side, and along the region's side (from its corner).
            let t = quilt.along(pc, x);
            let f = pc.piece.at[0] + (pc.piece.at[1] - pc.piece.at[0]) * x;
            let asked = c.jet.map_or(1, |j| j.order);
            let ends = [(corners.get(pc.side_of).copied(), f), (corners.get((pc.side_of + 1) % n.max(1)).copied(), 1.0 - f)];
            let ask = Asked::near(asked, ends);
            let clear = f > CORNER_SHARE && f < 1.0 - CORNER_SHARE && ask.full == asked;
            let (uv, (du, dv, sign)) = station_on(side, t);
            // The Coons start's cross derivative turned about the edge into the neighbour's
            // tangent plane: its part along the edge kept, the rest laid along the leave
            // direction at its own length. At a corner it is the next side's tangent, which the
            // patch's cross derivative is there whatever its inside (module docs).
            let d = p.eval(uv[0], uv[1], du, dv)? * sign;
            let slide = d.dot(c.normal.cross(c.leave));
            let speed = (d.dot(d) - slide * slide).max(0.0).sqrt();
            let tilt = edges.get(k).and_then(|e| e.tangent(param)).map_or(0.0, |d| d.dot(c.normal).abs().clamp(0.0, 1.0).det_asin());
            out.push(Station {
                patch,
                side,
                t,
                across: c,
                order: ask.order(),
                full: ask.full,
                fade: ask.fade,
                tilt,
                held: ask.held,
                clear,
                speed,
                slide,
            });
        }
    }
    Ok(out)
}

/// The fill's free control points by least squares (module docs), the fairing
/// `heavier` times its least weight (more where that is singular), and what they achieve. Once
/// `stop()` turns true no further round is made.
fn solve(mut quilt: Quilt, stations: &[Station], spec: &IsoSpec, heavier: f64, stop: Stop) -> SplineResult<(Quilt, Achieved, Along)> {
    if quilt.unknowns == 0 {
        let located = spec.points.iter().map(|point| nearest(&quilt, *point)).collect::<Vec<_>>();
        let count = quilt.patches.iter().map(|patch| station_count(&patch.spaces[0])).max().unwrap_or(0);
        let (report, along) = measure(&quilt, stations, spec.points, &located, count)?;
        return Ok((quilt, report, along));
    }
    let most = Quilt::most_unknowns(!quilt.spokes.is_empty());
    if quilt.unknowns > most {
        return Err(SplineError::TooLarge(format!("{} free control points (at most {most})", quilt.unknowns)));
    }
    let fairing = stations.iter().map(Station::order).max().unwrap_or(1).max(1) + 1;
    let energy: Vec<Vec<(usize, usize, f64)>> = quilt.patches.iter().map(|p| energy(p, fairing)).collect::<SplineResult<_>>()?;
    let mut located: Vec<(usize, [f64; 2])> = Vec::new();
    let mut report = Achieved::default();
    let mut along = Along::default();
    let spoke_count = quilt.patches.iter().map(|p| station_count(&p.spaces[0])).max().unwrap_or(0);
    let top = stations.iter().map(Station::order).max().unwrap_or(1);
    // The mean span of each space of a patch.
    let span = |p: &Patch| p.spaces.clone().map(|s| 1.0 / breaks(&s).len().saturating_sub(1).max(1) as f64);
    let rounds = if top >= 2 { ROUNDS_PER_ORDER * top } else { ROUNDS };
    let smooth = knot_line_rows(&quilt, spec.angle_tol)?;
    // The fairing term resolves the conditions' null space. Its bias must be
    // smaller than the requested guide accuracy, including on large parts or at
    // tighter tolerances; refining the same biased problem cannot fix that bias.
    let controls = quilt.patches.iter().flat_map(|patch| patch.net.iter().copied());
    let regularization =
        solidcore_nurbs::form_fill::guide_regularization(controls.map(|p| [p.x, p.y, p.z]), spec.points.iter().map(|p| [p.x, p.y, p.z]), spec.tol);
    // The free points are solved for as offsets from a point of the fill, so a fill far from
    // the origin is the one near it moved (see [`least_squares`]).
    let origin = quilt.patches.first().and_then(|p| p.net.first()).copied().unwrap_or(Vec3::ZERO);
    for round in 0..rounds {
        if round > 0 && stop() {
            break;
        }
        let mut rows: Vec<Row> = smooth.clone();
        for s in stations {
            let Some(patch) = quilt.patches.get(s.patch) else { continue };
            // The span across the side: of v for sides 0 and 2, of u for 1 and 3.
            linkage_rows(&mut rows, patch, s, span(patch).get(1 - s.side % 2).copied().unwrap_or(1.0))?;
        }
        // Across each spoke the two patches' derivatives away from it are opposed, up to the
        // gluing functions (module docs).
        for seam in &quilt.spokes {
            let ((pa, sa), (pb, sb)) = (seam.a, seam.b);
            let (Some(a), Some(b)) = (quilt.patches.get(pa), quilt.patches.get(pb)) else { continue };
            for i in 0..spoke_count {
                let t = (i as f64 + 0.5) / spoke_count as f64;
                if seam.near_kink(t, CLASH_SHARE) {
                    continue;
                }
                let (ua, ub) = seam.at(t);
                let (alpha, beta) = seam.gluing(t);
                // Away from each patch: against its derivative into it.
                let ((_, (da, ea, ga)), (_, (db, eb, gb))) = (station_on(sa, t), station_on(sb, 1.0 - t));
                let (la, ma, ha) = along_side(sa);
                let scaled = |row: Vec<(usize, usize, f64)>, c: f64| row.into_iter().map(|(i, j, x)| (i, j, c * x)).collect::<Vec<_>>();
                on_each_axis(
                    &mut rows,
                    &[
                        (pa, scaled(a.row(ua[0], ua[1], da, ea)?, -ga)),
                        (pb, scaled(b.row(ub[0], ub[1], db, eb)?, -gb * beta)),
                        (pa, scaled(a.row(ua[0], ua[1], la, ma)?, -alpha * ha)),
                    ],
                    Vec3::ZERO,
                    1.0,
                );
            }
        }
        for (p, (patch, uv)) in spec.points.iter().zip(&located) {
            let Some(on) = quilt.patches.get(*patch) else { continue };
            on_each_axis(&mut rows, &[(*patch, on.row(uv[0], uv[1], 0, 0)?)], *p - origin, 1.0);
        }

        let weighted = |k: f64| least_squares(&quilt, &rows, &energy, regularization * k, origin);
        // Only a solve that fails is weighted again: every other fill keeps its points.
        let solved = match weighted(heavier) {
            Ok(solved) => solved,
            Err(first) => HEAVIER_FAIRING.iter().filter(|k| **k > heavier).find_map(|k| weighted(*k).ok()).ok_or(first)?,
        };
        quilt.set(&solved);
        located = spec.points.iter().map(|p| nearest(&quilt, *p)).collect();
        (report, along) = measure(&quilt, stations, spec.points, &located, spoke_count)?;
        // With a heavier fairing the rounds hardly move the fill: one that folds or misses its
        // neighbours after the first does after the last, so the others are not spent on it.
        if heavier > 1.0 && (quilt.patches.iter().any(folds) || along.angle.iter().any(|a| *a > spec.angle_tol)) {
            break;
        }
        let relinearise = top >= 2 || !spec.points.is_empty();
        if !relinearise && round == 0 {
            break;
        }
    }
    Ok((quilt, report, along))
}

/// Rows that keep a patch tangent continuous across its own C0 knot lines (a break where a
/// side is only C0 in its parameter, such as a circle's quarter joint once in homogeneous form):
/// along the line `u = x` (or `v = x`), at stations, the derivative across it from the right is
/// the one from the left times `r`, the ratio the two sides crossing the line have there (they
/// are tangent continuous, their speeds may differ), blended linearly between them; at the sides
/// the rows hold by construction. A line where a crossing side turns a corner is left alone: no
/// surface is tangent across it there. A three-sided patch's pole takes the other side's ratio.
fn knot_line_rows(quilt: &Quilt, angle_tol: f64) -> SplineResult<Vec<Row>> {
    let mut rows = Vec::new();
    for (k, patch) in quilt.patches.iter().enumerate() {
        for d in 0..2 {
            let (Some(space), Some(other)) = (patch.spaces.get(d), patch.spaces.get(1 - d)) else { continue };
            let count = station_count(other);
            for (x, m) in interior_knots(space) {
                if m < space.degree() {
                    continue;
                }
                let across = |t: f64, left: bool| across_knot_line(patch, d, x, t, left);
                let Some([r0, r1]) = knot_line_ratio(patch, d, x, angle_tol)? else { continue };
                for i in 0..count {
                    let t = (i as f64 + 0.5) / count as f64;
                    let r = r0 * (1.0 - t) + r1 * t;
                    let mut terms = across(t, false)?;
                    terms.extend(across(t, true)?.into_iter().map(|(i, j, c)| (i, j, -r * c)));
                    on_each_axis(&mut rows, &[(k, terms)], Vec3::ZERO, 1.0);
                }
            }
        }
    }
    Ok(rows)
}

/// The one-sided derivative across the knot line at `x` along direction `d` of `patch`, at `t`
/// along the line, as coefficients on its control points.
fn across_knot_line(patch: &Patch, d: usize, x: f64, t: f64, left: bool) -> SplineResult<Vec<(usize, usize, f64)>> {
    let ([u, v], [du, dv], side) = if d == 0 { ([x, t], [1, 0], [left, false]) } else { ([t, x], [0, 1], [false, left]) };
    patch.row_sided(u, v, du, dv, side)
}

/// How fast `patch` leaves the knot line at `x` along direction `d` against how fast it comes to
/// it, at the line's two ends: the ratio is linear between them. `None` where the loop itself
/// turns there by more than `angle_tol`, so the patch cannot be tangent across the line.
fn knot_line_ratio(patch: &Patch, d: usize, x: f64, angle_tol: f64) -> SplineResult<Option<[f64; 2]>> {
    let speed = |t: f64, left: bool| -> SplineResult<Vec3> {
        Ok(across_knot_line(patch, d, x, t, left)?.iter().fold(Vec3::ZERO, |s, (i, j, c)| s + patch.at(*i, *j) * *c))
    };
    let ratio = |t: f64| -> SplineResult<Option<f64>> { Ok(cad_geom::vec_geom::speed_ratio(speed(t, true)?, speed(t, false)?, angle_tol.det_cos())) };
    Ok(match [ratio(0.0)?, ratio(1.0)?] {
        [Some(a), Some(b)] => Some([a, b]),
        [Some(a), None] | [None, Some(a)] if patch.pole && d == 1 => Some([a, a]),
        _ => None,
    })
}

/// A station's rows (module docs), linearised about the patch as it stands:
/// - G1: `n·c′ = 0`, and the weak Hermite rows `w·c′ = s`, `t·c′ = a` in the neighbour's tangent
///   plane only (`t = n × w`), so they never pull against the G1 row;
/// - orders k = 2 … n: `n·c⁽ᵏ⁾ = T_k(x₁ … x_{k−1})` ([`crate::linkage::Jet::linearised`]) by
///   Newton's method: `T_k` is replaced by its tangent at the last solution's `x⁰`, so the row is
///   `n·c⁽ᵏ⁾ − Σ_j ∇_j T_k · x_j = T_k(x⁰) − Σ_j ∇_j T_k · x_j⁰`, with `x_j = (t·c⁽ʲ⁾, w·c⁽ʲ⁾)`
///   and `c⁽ʲ⁾ = signʲ ∂ʲS` across. Each is weighed by `hᵏ⁻¹` against the G1 row (`h` the span),
///   so every order says how far it misses over one span and none swamps the others as the
///   spans shrink.
fn linkage_rows(rows: &mut Vec<Row>, patch: &Patch, s: &Station, span: f64) -> SplineResult<()> {
    let (uv, (du, dv, sign)) = station_on(s.side, s.t);
    let (n, w) = (s.across.normal, s.across.leave);
    let t = n.cross(w);
    let order = s.order();
    // The coefficients of c′ … c⁽ⁿ⁾ on the control points.
    let derivative: Vec<Vec<(usize, usize, f64)>> = (1..=order)
        .map(|k| {
            let sign_k = sign.det_powi(k as i32);
            Ok(patch.row(uv[0], uv[1], k * du, k * dv)?.into_iter().map(|(i, j, c)| (i, j, c * sign_k)).collect())
        })
        .collect::<SplineResult<_>>()?;
    let Some(first) = derivative.first() else { return Ok(()) };
    // G1 at its full weight: a station asks it only where it is held to the angle tolerance
    // ([`Asked`]), so faded there it let the fill miss by up to ten times the tolerance just past
    // a corner whose tangent planes disagree (#27981).
    rows.push(Row { terms: along(s.patch, first, n), value: 0.0, weight: 1.0 });
    for (dir, value) in [(w, s.speed), (t, s.slide)] {
        rows.push(Row { terms: along(s.patch, first, dir), value, weight: HERMITE_WEIGHT });
    }
    let Some(jet) = s.across.jet else { return Ok(()) };
    let c = linkage(patch, s, jet.order)?;
    let x0: Vec<[f64; 2]> = c.iter().map(|d| [d.dot(t), d.dot(w)]).collect();
    let Some(targets) = jet.linearised(&x0) else { return Ok(()) };
    for (k, target) in (2..=order).zip(targets) {
        let Some(top) = derivative.get(k - 1) else { continue };
        let mut terms = along(s.patch, top, n);
        let mut value = target.value;
        for (j, (g, x)) in target.gradient.iter().zip(&x0).enumerate().take(k - 1) {
            let Some(cj) = derivative.get(j) else { continue };
            terms.extend(along(s.patch, cj, (t * g[0] + w * g[1]) * -1.0));
            value -= g[0] * x[0] + g[1] * x[1];
        }
        let fade = if k <= s.full { 1.0 } else { s.fade };
        rows.push(Row { terms, value, weight: fade * span.det_powi(k as i32 - 1) });
    }
    Ok(())
}

/// A patch's fairing energy for a fill asked G^n, between its control points (flat indices): the
/// thin plate (order 2) plus, for n ≥ 2, the energy of order `m = n + 1`, each scaled to unit
/// trace ([`energy_of`]). The higher order leaves the change the conditions ask (of curvature,
/// of its rate…) spread over the fill rather than squeezed into the first span along its edges;
/// the thin plate, whose null space (the planes) the loop pins, keeps the system definite where
/// the higher order's (polynomials of degree below m) is not.
fn energy(patch: &Patch, m: usize) -> SplineResult<Vec<(usize, usize, f64)>> {
    let thin = energy_of(patch, 2)?;
    if m <= 2 {
        return Ok(thin);
    }
    let high = energy_of(patch, m)?;
    let trace = |e: &[(usize, usize, f64)]| e.iter().filter(|(a, b, _)| a == b).map(|(_, _, x)| *x).sum::<f64>();
    let (t2, tm) = (trace(&thin), trace(&high));
    if !(t2 > 0.0 && tm > 0.0) {
        return Ok(thin);
    }
    Ok(thin.into_iter().map(|(a, b, x)| (a, b, x / t2)).chain(high.into_iter().map(|(a, b, x)| (a, b, x / tm))).collect())
}

/// A patch's fairing energy of order `m` between its control points (flat indices):
/// `∫∫ Σ_r C(m, r) |∂ᵘʳ ∂ᵥᵐ⁻ʳ S|²`, the terms `G⁽ʳ⁾ ⊗ G⁽ᵐ⁻ʳ⁾` of the spaces' Gram matrices (order 2
/// is the thin plate `∫∫ |S_uu|² + 2|S_uv|² + |S_vv|²`).
fn energy_of(patch: &Patch, m: usize) -> SplineResult<Vec<(usize, usize, f64)>> {
    let (gu, gv) = (gram(&patch.spaces[0], m)?, gram(&patch.spaces[1], m)?);
    let at = |g: &[Vec<Vec<f64>>], r: usize, a: usize, b: usize| g.get(r).and_then(|x| x.get(a)).and_then(|x| x.get(b)).copied().unwrap_or(0.0);
    let binom = |n: usize, k: usize| (0..k).fold(1.0, |c, i| c * (n - i) as f64 / (i + 1) as f64);
    let [cu, cv] = patch.counts();
    // Two functions of a space overlap only near each other: where every Gram matrix of a side
    // has a zero, so has the energy, and most pairs are such.
    let overlapping = |g: &[Vec<Vec<f64>>], n: usize| -> Vec<Vec<usize>> {
        (0..n).map(|a| (0..n).filter(|&b| (0..=m).any(|r| at(g, r, a, b) != 0.0)).collect()).collect()
    };
    let (us, vs) = (overlapping(&gu, cu), overlapping(&gv, cv));
    let mut out = Vec::new();
    for (j, ls) in vs.iter().enumerate() {
        for &l in ls {
            for (i, ks) in us.iter().enumerate() {
                for &k in ks {
                    let e: f64 = (0..=m).map(|r| binom(m, r) * at(&gu, r, i, k) * at(&gv, m - r, j, l)).sum();
                    if e != 0.0 {
                        out.push((i + cu * j, k + cu * l, e));
                    }
                }
            }
        }
    }
    Ok(out)
}

/// The Gram matrices `∫ N_a⁽ʳ⁾ N_b⁽ʳ⁾` of a space's basis for r = 0 … m (Gauss–Legendre on
/// each span, exact for the degrees used).
fn gram(s: &Space, m: usize) -> SplineResult<Vec<Vec<Vec<f64>>>> {
    let n = s.count();
    let mut g: Vec<Vec<Vec<f64>>> = vec![vec![vec![0.0; n]; n]; m + 1];
    for w in breaks(s).windows(2) {
        let (lo, hi) = (w[0], w[1]);
        for (x, wt) in GAUSS6 {
            let t = 0.5 * (lo + hi) + 0.5 * (hi - lo) * x;
            let weight = 0.5 * (hi - lo) * wt;
            for (r, gr) in g.iter_mut().enumerate() {
                let (first, vals) = s.basis(t, r)?;
                for (a, va) in vals.iter().enumerate() {
                    for (c, vc) in vals.iter().enumerate() {
                        if let Some(cell) = gr.get_mut(first + a).and_then(|row| row.get_mut(first + c)) {
                            *cell += weight * va * vc;
                        }
                    }
                }
            }
        }
    }
    Ok(g)
}

/// The free points minimising the weighted rows' squares plus a vanishing multiple of the
/// patches' energy, the loop's rows held: the normal equations, solved by Cholesky.
///
/// The points are taken as offsets from `origin`, a point of the fill: rows of a position give
/// theirs from it, and the other rows (of derivatives) and the energy do not change when every
/// point moves alike. Solved about the world origin instead, a fill a metre from it came out
/// microns from the same fill near it, and millimetres off a kilometre out (the energy that
/// decides the free points is weak against the rounding of coordinates that large).
fn least_squares(quilt: &Quilt, rows: &[Row], energy: &[Vec<(usize, usize, f64)>], regularization: f64, origin: Vec3) -> SplineResult<Vec<Vec3>> {
    let dim = 3 * quilt.unknowns;
    let mut a = if quilt.spokes.is_empty() { Normal::new(dim, bandwidth(quilt, rows, energy))? } else { Normal::blocks(block_owners(quilt))? };
    let mut b = vec![0.0; dim];
    let value = |p: usize, flat: usize| quilt.patches.get(p).and_then(|x| x.net.get(flat)).copied().unwrap_or(Vec3::ZERO) - origin;
    let mut condition_trace = 0.0;
    for r in rows {
        let mut unknown: Vec<(usize, f64)> = Vec::new();
        let mut known = 0.0;
        for t in &r.terms {
            let flat = quilt.patches.get(t.patch).map_or(0, |p| p.flat(t.i, t.j));
            let v = value(t.patch, flat);
            for (k, (f, x)) in [t.along.x, t.along.y, t.along.z].into_iter().zip([v.x, v.y, v.z]).enumerate() {
                if f == 0.0 {
                    continue;
                }
                match quilt.terms(t.patch, flat) {
                    Some(terms) => unknown.extend(terms.iter().map(|&(id, c)| (3 * id + k, f * c))),
                    None => known += f * x,
                }
            }
        }
        let rhs = r.value - known;
        let w2 = r.weight * r.weight;
        for &(x, cx) in &unknown {
            for &(y, cy) in &unknown {
                a.add(x, y, w2 * cx * cy);
            }
            if let Some(cell) = b.get_mut(x) {
                *cell += w2 * cx * rhs;
            }
            condition_trace += w2 * cx * cx;
        }
    }
    // The energy decides what the rows leave free; with no rows it is all there is.
    let energy_trace: f64 = energy
        .iter()
        .enumerate()
        .flat_map(|(p, e)| e.iter().filter(move |(x, y, _)| x == y && quilt.terms(p, *x).is_some()))
        .map(|(_, _, e)| 3.0 * e)
        .sum();
    let lambda = if condition_trace > 0.0 && energy_trace > 0.0 { regularization * condition_trace / energy_trace } else { 1.0 };
    for (p, entries) in energy.iter().enumerate() {
        for &(f, g, e) in entries {
            let Some(xs) = quilt.terms(p, f) else { continue };
            let ys = quilt.terms(p, g);
            for &(x, cx) in xs.iter() {
                match &ys {
                    Some(ys) => {
                        for &(y, cy) in ys.iter() {
                            for k in 0..3 {
                                a.add(3 * x + k, 3 * y + k, lambda * e * cx * cy);
                            }
                        }
                    }
                    None => {
                        let fixed = value(p, g);
                        for (k, v) in [fixed.x, fixed.y, fixed.z].into_iter().enumerate() {
                            if let Some(cell) = b.get_mut(3 * x + k) {
                                *cell -= lambda * e * cx * v;
                            }
                        }
                    }
                }
            }
        }
    }
    let x = a.solve(b)?;
    Ok((0..quilt.unknowns)
        .map(|i| {
            origin
                + Vec3::new(x.get(3 * i).copied().unwrap_or(0.0), x.get(3 * i + 1).copied().unwrap_or(0.0), x.get(3 * i + 2).copied().unwrap_or(0.0))
        })
        .collect())
}

/// The widest coupling between two unknowns (coordinates) in any row or energy term: the
/// normal equations' half bandwidth.
fn bandwidth(quilt: &Quilt, rows: &[Row], energy: &[Vec<(usize, usize, f64)>]) -> usize {
    let slot = |p: usize, i: usize, j: usize| quilt.patches.get(p).and_then(|x| quilt.slots.get(p)?.get(x.flat(i, j)).copied().flatten());
    let mut bw = 0usize;
    for r in rows {
        let ids = r.terms.iter().filter_map(|t| slot(t.patch, t.i, t.j));
        let (lo, hi) = ids.fold((usize::MAX, 0usize), |(lo, hi), x| (lo.min(x), hi.max(x)));
        if lo <= hi {
            bw = bw.max(3 * (hi - lo) + 2);
        }
    }
    for (p, entries) in energy.iter().enumerate() {
        let Some(slots) = quilt.slots.get(p) else { continue };
        for &(f, g, _) in entries {
            if let (Some(Some(x)), Some(Some(y))) = (slots.get(f), slots.get(g)) {
                bw = bw.max(3 * x.abs_diff(*y) + 2);
            }
        }
    }
    bw
}

fn block_owners(quilt: &Quilt) -> Vec<Option<usize>> {
    let mut holders: Vec<Vec<usize>> = vec![Vec::new(); quilt.unknowns];
    for (p, slots) in quilt.slots.iter().enumerate() {
        let tied = quilt.tied.get(p).into_iter().flat_map(|t| t.values().flatten().map(|(id, _)| id));
        for id in slots.iter().flatten().chain(tied) {
            if let Some(h) = holders.get_mut(*id)
                && !h.contains(&p)
            {
                h.push(p);
            }
        }
    }
    let owner = holders.iter().flat_map(|h| {
        let o = if let [p] = h.as_slice() { Some(*p) } else { None };
        [o; 3]
    });
    owner.collect()
}

/// What the fill achieves at the stations, across the spokes and at the points.
fn measure(
    quilt: &Quilt,
    stations: &[Station],
    points: &[Vec3],
    located: &[(usize, [f64; 2])],
    spoke_count: usize,
) -> SplineResult<(Achieved, Along)> {
    let mut r = Achieved::default();
    let mut along = Along::default();
    let mut jumps = [0.0f64; MAX_CONTINUITY + 1];
    for s in stations {
        let Some(patch) = quilt.patches.get(s.patch) else { continue };
        let (uv, _) = station_on(s.side, s.t);
        let Some(normal) = patch.normal(uv[0], uv[1]) else { continue };
        let a = normal.dot(s.across.normal).abs().clamp(0.0, 1.0).det_acos();
        r.normal_deviation_all = r.normal_deviation_all.max(a);
        let d = s.side % 2;
        if s.held {
            r.normal_deviation = r.normal_deviation.max(a);
            r.normal_excess = r.normal_excess.max(a - s.tilt);
            if let Some(x) = along.angle.get_mut(d) {
                *x = x.max(a - s.tilt);
            }
        }
        if s.order() < 2 || !s.clear {
            continue;
        }
        // The linkage curve's height above the neighbour, per unit length along its foot.
        let c = linkage(patch, s, s.across.jet.map_or(1, |j| j.order))?;
        let n = s.across.normal;
        let Some(first) = c.first() else { continue };
        let foot = (*first - n * first.dot(n)).len().max(1e-300);
        for (k, want) in (2..).zip(targets(s, &c)) {
            let (Some(ck), Some(jump)) = (c.get(k - 1), jumps.get_mut(k)) else { continue };
            let here = ((n.dot(*ck) - want) / foot.det_powi(k as i32)).abs();
            *jump = jump.max(here);
            if let Some(x) = along.jumps.get_mut(d).and_then(|j| j.get_mut(k)) {
                *x = x.max(here);
            }
        }
    }
    // Across the spokes, clear of the vertices inside the loop.
    for seam in &quilt.spokes {
        let (Some(a), Some(b)) = (quilt.patches.get(seam.a.0), quilt.patches.get(seam.b.0)) else { continue };
        for i in 0..spoke_count {
            let t = (i as f64 + 0.5) / spoke_count as f64;
            let (ua, ub) = seam.at(t);
            if let (Some(na), Some(nb)) = (a.normal(ua[0], ua[1]), b.normal(ub[0], ub[1])) {
                let a = na.dot(nb).clamp(-1.0, 1.0).det_acos();
                r.normal_deviation_all = r.normal_deviation_all.max(a);
                if !seam.near_inner(t, CLASH_SHARE) && !seam.near_kink(t, CLASH_SHARE) {
                    r.normal_deviation = r.normal_deviation.max(a);
                    r.normal_excess = r.normal_excess.max(a);
                    along.angle = along.angle.map(|x| x.max(a));
                }
            }
        }
    }
    r.jumps = jumps;
    for (p, (patch, uv)) in points.iter().zip(located) {
        if let Some(on) = quilt.patches.get(*patch) {
            r.point_deviation = r.point_deviation.max(on.eval(uv[0], uv[1], 0, 0)?.dist(*p));
        }
    }
    Ok((r, along))
}

/// What a fit achieves at the stations of the sides running along u (`[0]`) and along v (`[1]`):
/// where it falls short, the spans that way are halved.
#[derive(Clone, Copy, Debug, Default)]
struct Along {
    angle: [f64; 2],
    jumps: [[f64; MAX_CONTINUITY + 1]; 2],
}

impl Along {
    /// The directions whose sides miss the angle tolerance, or an order's ([`within_order`]).
    fn missing(&self, order: usize, size: f64, angle_tol: f64) -> [bool; 2] {
        [0, 1]
            .map(|d| self.angle.get(d).is_some_and(|a| *a > angle_tol) || self.jumps.get(d).is_some_and(|j| !within_order(j, order, size, angle_tol)))
    }
}

/// The patch and parameters of the fill's point nearest `p`: the nearest of a grid of samples
/// on every patch, then Gauss–Newton inside that patch's square.
fn nearest(quilt: &Quilt, p: Vec3) -> (usize, [f64; 2]) {
    const GRID: usize = 24;
    let mut best = (f64::INFINITY, 0usize, [0.5, 0.5]);
    for (k, patch) in quilt.patches.iter().enumerate() {
        for i in 0..=GRID {
            for j in 0..=GRID {
                let uv = [i as f64 / GRID as f64, j as f64 / GRID as f64];
                if let Ok(q) = patch.eval(uv[0], uv[1], 0, 0) {
                    let d = q.dist(p);
                    if d < best.0 {
                        best = (d, k, uv);
                    }
                }
            }
        }
    }
    let (_, k, [mut u, mut v]) = best;
    let Some(patch) = quilt.patches.get(k) else { return (k, [u, v]) };
    for _ in 0..30 {
        let (Ok(q), Ok(a), Ok(b)) = (patch.eval(u, v, 0, 0), patch.eval(u, v, 1, 0), patch.eval(u, v, 0, 1)) else { break };
        let r = q - p;
        let (aa, ab, bb) = (a.dot(a), a.dot(b), b.dot(b));
        let det = aa * bb - ab * ab;
        if !(det.abs() > 1e-300) {
            break;
        }
        let (ga, gb) = (a.dot(r), b.dot(r));
        u = (u - (bb * ga - ab * gb) / det).clamp(0.0, 1.0);
        v = (v - (aa * gb - ab * ga) / det).clamp(0.0, 1.0);
    }
    (k, [u, v])
}

/// Whether a patch folds back on itself: on a grid of its parameters, its normal reverses between
/// neighbouring points (the surface turns back over itself), or vanishes inside it. A patch may
/// turn its normal through more than a right angle overall (a dome meeting a tube's wall, a
/// window round more than half a cylinder): only a reversal between neighbours is a fold. The
/// normal may vanish at a corner (where two sides run on straight, as on a closed loop's pieces)
/// and on a three-sided patch's pole at u = 0.
fn folds(patch: &Patch) -> bool {
    let n = FOLD_SAMPLES;
    if patch.normal(0.5, 0.5).is_none() {
        return true;
    }
    let at = |i: usize, j: usize| patch.normal(i as f64 / n as f64, j as f64 / n as f64);
    let mut grid: Vec<Option<Vec3>> = Vec::with_capacity((n + 1) * (n + 1));
    for i in 0..=n {
        for j in 0..=n {
            let normal = at(i, j);
            let excused = (patch.pole && i == 0) || ((i == 0 || i == n) && (j == 0 || j == n));
            if normal.is_none() && !excused {
                return true;
            }
            grid.push(normal);
        }
    }
    let get = |i: usize, j: usize| grid.get(i * (n + 1) + j).copied().flatten();
    for i in 0..=n {
        for j in 0..=n {
            let Some(a) = get(i, j) else { continue };
            for (k, l) in [(i + 1, j), (i, j + 1)] {
                if k <= n && l <= n && get(k, l).is_some_and(|b| a.dot(b) <= 0.0) {
                    return true;
                }
            }
        }
    }
    false
}

/// The fill with its middle filled out by `crown` times the loop's `size` along the normals (to
/// the side the neighbours' normals face), on
/// control points clear of the rows the conditions hold (n + 1 rows from a G^n edge), so the loop and the conditions across it do not move. One patch
/// rises by `16·u(1−u)·v(1−v)`; patches about a centre by `u(2−u)·v(2−v)`, nought on the loop and
/// one at the centre, the same on a spoke from either side.
fn crowned(mut quilt: Quilt, stations: &[Station], spec: &IsoSpec, size: f64) -> SplineResult<Quilt> {
    let crown = spec.crown;
    if crown == 0.0 {
        return Ok(quilt);
    }
    let held = 1 + stations.iter().map(Station::order).max().unwrap_or(0);
    // Out to the side the neighbours' normals face (the patches all turn one way).
    let mut facing = 0.0;
    for s in stations {
        let (uv, _) = station_on(s.side, s.t);
        if let Some(n) = quilt.patches.get(s.patch).and_then(|p| p.normal(uv[0], uv[1])) {
            facing += n.dot(s.across.normal);
        }
    }
    let out = if facing < 0.0 { -1.0 } else { 1.0 };
    let layout = quilt.layout;
    let about_centre = layout != Layout::One;
    let bump = |k: usize, x: f64, y: f64| match layout {
        Layout::One => 16.0 * x * (1.0 - x) * y * (1.0 - y),
        Layout::Centre => x * (2.0 - x) * y * (2.0 - y),
        // The ring's patches rise from the loop (v = 0) to one at the inner patch, which is one.
        Layout::Ring if k < 4 => y * (2.0 - y),
        Layout::Ring => 1.0,
    };
    let mut moved = std::collections::HashMap::new();
    for (k, patch) in quilt.patches.iter().enumerate() {
        let [cu, cv] = patch.counts();
        let (gu, gv) = (greville(&patch.spaces[0]), greville(&patch.spaces[1]));
        // The rows clear of those the conditions hold: from the loop's sides of each patch (a
        // ring patch's sides across the loop are spokes, the inner patch has none).
        let (ring, inside) = (layout == Layout::Ring && k < 4, layout == Layout::Ring && k >= 4);
        let first = |across_loop: bool| if inside || (ring && across_loop) { 0 } else { held };
        let far = |c: usize| if about_centre { c } else { c.saturating_sub(held) };
        for j in first(false)..far(cv) {
            for i in first(true)..far(cu) {
                let Some(Some(id)) = quilt.slots.get(k).and_then(|s| s.get(patch.flat(i, j))) else { continue };
                let (x, y) = (gu.get(i).copied().unwrap_or(0.5), gv.get(j).copied().unwrap_or(0.5));
                let Some(n) = patch.normal(x, y) else { continue };
                moved.entry(*id).or_insert_with(|| n * (out * crown * size * bump(k, x, y)));
            }
        }
    }
    if moved.is_empty() {
        return Err(SplineError::Unsupported("a crown on a fill with no room inside its held rows".into()));
    }
    if spec.crease_free {
        crease_free(&quilt, &mut moved, spec.angle_tol)?;
    }
    let mut values = quilt.values();
    for (id, by) in moved {
        if let Some(x) = values.get_mut(id) {
            *x += by;
        }
    }
    quilt.set(&values);
    Ok(quilt)
}

/// Makes a crown keep the fill tangent across its knot lines ([`knot_line_rows`]). `moved` is how
/// far the crown moves each unknown. Where a knot is as many times as the degree, the row of
/// control points on its line is what joins the two sides: its move becomes the average of the
/// rows' beside it that leaves the line as many times faster than it comes to it as the fill does
/// ([`knot_line_ratio`]). Rows the conditions hold, and lines the loop itself turns at, are left.
/// So is a fill of degree one, whose rows all lie on knot lines. Refused where the conditions hold
/// the rows on both sides of a line the crown moves: tangent there, the crown would be flattened.
fn crease_free(quilt: &Quilt, moved: &mut std::collections::HashMap<usize, Vec3>, angle_tol: f64) -> SplineResult<()> {
    for (k, patch) in quilt.patches.iter().enumerate() {
        for d in 0..2 {
            let (Some(space), Some(other)) = (patch.spaces.get(d), patch.spaces.get(1 - d)) else { continue };
            let (degree, knots) = (space.degree(), space.knots());
            if degree < 2 {
                continue;
            }
            for (x, m) in interior_knots(space) {
                if m != degree {
                    continue;
                }
                let Some([r0, r1]) = knot_line_ratio(patch, d, x, angle_tol)? else { continue };
                let first = knots.partition_point(|k| *k < x);
                // The row on the line, and the knots before and after it.
                let Some(row) = first.checked_sub(1) else { continue };
                let (Some(before), Some(after)) = (knots.get(row), knots.get(first + m)) else { continue };
                for (c, t) in greville(other).into_iter().enumerate() {
                    let place = |r: usize| if d == 0 { (r, c) } else { (c, r) };
                    let (i, j) = place(row);
                    let Some(Some(id)) = quilt.slots.get(k).and_then(|s| s.get(patch.flat(i, j))) else { continue };
                    if !moved.contains_key(id) {
                        continue;
                    }
                    let beside = |r: usize, span: f64| {
                        let (i, j) = place(r);
                        let terms = quilt.terms(k, patch.flat(i, j));
                        let by =
                            terms.iter().flat_map(|t| t.iter()).fold(Vec3::ZERO, |s, &(id, c)| s + moved.get(&id).copied().unwrap_or(Vec3::ZERO) * c);
                        (by, patch.weight(i, j) / span)
                    };
                    let ((a, wa), (b, wb)) = (beside(row - 1, x - before), beside(row + 1, after - x));
                    if a == Vec3::ZERO && b == Vec3::ZERO {
                        return Err(SplineError::Unsupported("a crown kept tangent across a break with no room beside it".into()));
                    }
                    let wa = wa * (r0 * (1.0 - t) + r1 * t);
                    moved.insert(*id, (a * wa + b * wb) * (1.0 / (wa + wb)));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "fill_iso_tests.rs"]
mod tests;
