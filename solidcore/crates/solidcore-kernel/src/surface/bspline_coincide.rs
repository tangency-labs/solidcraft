//! Certified exact coincidence of two rational tensor-product B-spline surfaces.
//!
//! Not upstream. Two exact B-spline surfaces `A(u, v)` and `B(s, t)` (with positive weights and
//! exact control-net definitions, never fitted procedural approximations) are certified coincident
//! over a common parameter grid ONLY by proving an explicit axis-aligned affine parameter witness
//! `phi: (u, v) -> (s, t)` and verifying componentwise vanishing of the homogeneous projective
//! cross-product
//!
//! `D_k(s, t) = X_{A,k}(s, t) W_B(s, t) - X_{B,k}(s, t) W_A(s, t) == 0`  (`k in {x, y, z}`)
//!
//! on every Bernstein coefficient of each common Bézier span in exact rational arithmetic.
//! Floating-point enclosures can only disprove candidate maps, not certify identity. Because Bernstein polynomials form a
//! basis, vanishing of all coefficients of `D_k` proves algebraic identity identically across the
//! span, handling unequal degrees, knot refinement, affine reparameterization, all 8 dihedral
//! orientations `(swap_uv, flip_u, flip_v)`, and arbitrary positive weight scaling
//! `(lambda X, lambda W)`.
//!
//! Partial coincidence (e.g. `S_1 = (u, v, h)` vs `S_2 = (u, v, h + (u - a)_+^3)`) is handled
//! span-by-span: coincident spans produce the exact union boundary (including internal peel lines),
//! while non-coincident spans adjacent to a peel line are certified separated only when an exact
//! graph-peel proof holds (identical projection onto a plane `d^perp`, global univalence of that
//! projection certified by projected tangent-cone cross products, and strict one-sign separation
//! along `d` after factoring out the exact B-spline continuity order `k = deg - mult` across the
//! peel knot). Unproved non-coincident spans remain `CellVerdict::Unresolved`.
//!
//! Deviations: none (no upstream counterpart). No recursion.

mod exact_rat;
mod exact_verify;
pub(crate) mod extrusion;

use cad_geom::interval::{next_down, next_up, norm3_upper, Ivl};

use crate::nurbs::math::NOW;
use crate::nurbs::srf_basic::Surface as NurbSurface;
use crate::surface::offset_definition::OffsetDefinition;
use crate::surface::procedural_blend::BlendRef;
use crate::surface::surface::Surface;

pub(crate) use exact_rat::cubic_at_least;
use exact_rat::ExactRat;
use exact_verify::{
    clamped_corner_intervals, dihedral_corner_mismatch, exact_bezier_identical_exact,
    exact_certify_with_map, exact_structural_full_coincidence, raw_dihedral_fp_mismatch,
    raw_map_has_point_mismatch, ExactAffineMap, ExactCertData, ExactNet, RawBSplineNet, RawPoles,
    MAX_RAW_WITNESS_KNOTS, MAX_RAW_WITNESS_KNOTS_BOOLEAN,
};

/// Fallible preallocation for exact and enclosure builders. An invalid or unallocatable
/// capacity declines this proof instead of panicking; callers can use their normal fallback.
fn try_vec<T>(capacity: usize) -> Option<Vec<T>> {
    let mut out = Vec::new();
    out.try_reserve_exact(capacity).ok()?;
    Some(out)
}

/// Whether `surface` is an exact B-spline control-net definition (never a fitted or uncertified
/// procedural approximation whose control net may deviate from its true surface definition).
#[must_use]
pub fn is_exact_bspline_definition(surface: &Surface) -> bool {
    !surface.net_is_fitted()
        && !surface
            .offset_definition()
            .is_some_and(OffsetDefinition::is_uncertified)
        && !matches!(
            surface.procedural_blend(),
            Some(BlendRef::Procedural(pb)) if pb.is_uncertified()
        )
        && !surface.kept_sweep().is_some_and(|sw| sw.bound() != 0.0)
}

/// Maximum degree of a single patch supported by the exact Bernstein product (62 = 31 + 31 fits
/// comfortably in `u128` binomials).
const MAX_PATCH_DEGREE: usize = 31;

/// Maximum number of common grid cells evaluated in one candidate check (guards against crafted
/// high-knot surfaces).
const MAX_GRID_CELLS: usize = 262_144;

/// Maximum exact work in one check of the boolean's question ([`BooleanQuestion`]), over all its
/// candidate maps: one unit per Bézier piece decomposed exactly and per grid cell restricted
/// exactly. A backstop: that question stops at the first cell that is not identical, so only a
/// pair that keeps matching cell after cell gets near it. One restriction of a high-degree span at
/// a non-dyadic split can take tens of milliseconds, so the grid cap alone (`MAX_GRID_CELLS`) let
/// such a pair run for hours. Past this budget the question answers `None` (not certified), and
/// the boolean falls back to its tolerance checks, as for any other unresolved pair. The other
/// callers (Midsurface's sheets, surface intersection's partial coincidence) ask no such question
/// and keep the unlimited proof.
const MAX_EXACT_WORK: usize = 16_384;

/// The yes/no question `Surface::base_coincidence_check` asks for booleans and split: is every
/// cell identical? Asked this way the proof stops at the first cell that is not, runs the exact
/// point witness on nets of up to [`MAX_RAW_WITNESS_KNOTS_BOOLEAN`] knots, spends at most `budget`
/// units of exact work ([`MAX_EXACT_WORK`]), and stops once `cancelled` or `stopped` returns
/// `true`. `cancelled` is asked before each unit and may count its calls (a kernel's fuel);
/// `stopped` is asked far more often, inside a unit too, and only reads the user's Cancel.
/// `direction_tests` is told how many directions its proof tests
/// ([`crate::kernel::WorkCounters::coincidence_direction_tests`]).
pub(super) struct BooleanQuestion<'a> {
    pub(super) cancelled: &'a dyn Fn() -> bool,
    pub(super) stopped: &'a dyn Fn() -> bool,
    pub(super) budget: usize,
    pub(super) direction_tests: &'a dyn Fn(u64),
}

/// The exact work one coincidence check may still do, and its caller's cancellation: unlimited
/// and never cancelled unless the caller asks the [`BooleanQuestion`].
pub(super) struct ExactWork<'a> {
    left: core::cell::Cell<usize>,
    cancelled: &'a dyn Fn() -> bool,
    stopped: &'a dyn Fn() -> bool,
    direction_tests: &'a dyn Fn(u64),
}

impl ExactWork<'_> {
    /// Work without a limit, that nothing stops.
    pub(super) const fn unlimited() -> ExactWork<'static> {
        ExactWork {
            left: core::cell::Cell::new(usize::MAX),
            cancelled: &|| false,
            stopped: &|| false,
            direction_tests: &|_| {},
        }
    }

    /// Takes `units` of exact work; `None` once the budget is spent or the caller has cancelled.
    pub(super) fn charge(&self, units: usize) -> Option<()> {
        if (self.cancelled)() {
            return None;
        }
        self.left.set(self.left.get().checked_sub(units)?);
        Some(())
    }

    /// `None` once the user has cancelled. It takes no work and spends no fuel, so the loops over
    /// exact coefficients ask it at every step: one unit of work on high-degree patches can take
    /// half a minute, and the proof about the overhanging parts takes no unit at all.
    pub(super) fn go_on(&self) -> Option<()> {
        (!(self.stopped)()).then_some(())
    }

    /// Counts `n` tests of a direction against a direction. Counted only: the budget is of
    /// exact work, and these are floating intervals.
    fn count_direction_tests(&self, n: u64) {
        (self.direction_tests)(n);
    }
}

/// Maximum Gauss-Newton iterations when proposing a sub-patch affine candidate.
const MAX_NEWTON_ITERS: usize = 40;

/// Maximum candidate affine maps checked in Stage 2.
const MAX_STAGE2_CANDIDATES: usize = 24;

/// A rational Bézier patch over parameter rectangle `[u0, u1] x [v0, v1]` with degrees `(du, dv)`
/// and homogeneous control points `[w*x, w*y, w*z, w]` (`(i, j)` at `i * (dv + 1) + j`).
#[derive(Clone, Debug)]
pub struct BezCell {
    /// Low u knot bound.
    pub u0: f64,
    /// High u knot bound.
    pub u1: f64,
    /// Low v knot bound.
    pub v0: f64,
    /// High v knot bound.
    pub v1: f64,
    /// Degree in u.
    pub du: usize,
    /// Degree in v.
    pub dv: usize,
    /// Homogeneous control net `(du + 1) * (dv + 1)`, row-major in `(u, v)`.
    pub c: Vec<[f64; 4]>,
    /// Outward componentwise error bound accumulated on homogeneous coordinates `0..3` during
    /// floating-point Boehm decomposition and de Casteljau restriction (`0.0` for exact inputs).
    pub err_xyz: f64,
    /// Outward error bound accumulated on homogeneous weights `c[*][3]` (`0.0` for exact inputs
    /// or non-rational constant-weight nets).
    pub err_w: f64,
}

/// Exact rational B-spline surface representation prepared for certified coincidence checks.
#[derive(Clone, Debug)]
pub struct SurfaceNet {
    /// Degree in u.
    pub u_degree: usize,
    /// Degree in v.
    pub v_degree: usize,
    /// Full u knot vector.
    pub u_knots: Vec<f64>,
    /// Full v knot vector.
    pub v_knots: Vec<f64>,
    /// Parameter domain `[u_min, u_max, v_min, v_max]`.
    pub domain: [f64; 4],
    /// Rational Bézier pieces decomposing this surface over `domain` (with outward error bounds).
    pub pieces: Vec<BezCell>,
    /// Original exact `f64` B-spline control net prior to floating-point Boehm decomposition
    /// (used by Stage 0 structural identity and exact `ExactRat` Boehm certification).
    raw_net: Option<RawBSplineNet>,
}

/// An explicit injective axis-aligned affine parameter map `phi: A -> B`.
///
/// - When `!swap_uv`: `(s, t) = (au * u + bu, av * v + bv)`.
/// - When `swap_uv`:  `(s, t) = (av * v + bv, au * u + bu)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AffineMap {
    /// Whether `A`'s `(u, v)` axes swap to `B`'s `(t, s)` axes.
    pub swap_uv: bool,
    /// Linear slope on `A`'s `u` coordinate (nonzero).
    pub au: f64,
    /// Affine offset on `A`'s `u` coordinate.
    pub bu: f64,
    /// Linear slope on `A`'s `v` coordinate (nonzero).
    pub av: f64,
    /// Affine offset on `A`'s `v` coordinate.
    pub bv: f64,
}

/// Certification verdict for one cell of the common overlap knot grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellVerdict {
    /// Proved algebraically identical (`X_A W_B - X_B W_A == 0` componentwise to exact rounding).
    Identical,
    /// Proved strictly separated on the cell outside any certified peel boundary via exact
    /// graph-peel reduction (`pi_d(A) == pi_d(B o phi)`, globally univalent `pi_d o A`, and
    /// strict uniform sign of `d . (X_A W_B - X_B W_A)` past the knot-continuity peel order).
    GraphPeelApart,
    /// Neither identical nor proved apart; must be handed to general SSI.
    Unresolved,
}

/// One directed axis-aligned segment of the boundary of the union of certified coincident cells,
/// in `A`'s parameter space `(u, v)` and oriented counterclockwise around the coincident region.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridSegment {
    /// Start `(u, v)` in `A`'s domain.
    pub start: (f64, f64),
    /// End `(u, v)` in `A`'s domain.
    pub end: (f64, f64),
}

/// Pre-normalized, origin-recentered rational Bézier representation of one exact boundary
/// sub-span produced directly inside `ExactRat` (so extreme homogeneous weight scales such as
/// `w = 2^-1070` or `w = 2^600` never underflow or overflow before normalization).
///
/// The represented curve is
/// `origin + (sum_i B_i(s) * rel_curve[i][0..3]) / (sum_i B_i(s) * rel_curve[i][3])`,
/// with `rel_curve[i][3] ∈ (0, 1]` and `conv_err` a certified `ExactRat`-proved upper bound
/// on the 3D conversion error `||P_f64(s) - P_exact(s)||_2` for all `s ∈ [0, 1]`.
#[derive(Clone, Debug, PartialEq)]
pub struct ExactSpanCurve {
    /// Exact-derived Cartesian origin (`P_exact(0)` rounded to finite `f64`).
    pub origin: [f64; 3],
    /// Weight-normalized (`w_max = 1`), origin-recentered homogeneous control poles
    /// `[ (X_i/W_i - origin_x) * (W_i/W_max), ..., W_i/W_max ]`.
    pub rel_curve: Vec<[f64; 4]>,
    /// Certified finite upper bound (proved directly inside `ExactRat`) on the 3D conversion
    /// error between the `f64` rational curve `origin + rel_curve(s)` and the untouched exact
    /// `ExactRat` boundary curve over all `s ∈ [0, 1]`.
    pub conv_err: f64,
}

/// One exact counterclockwise boundary segment of the union of certified `Identical` cells,
/// carrying exact `ExactRat`-computed knot vertices in both `A` and `B`, per-span polynomial
/// degrees, exact pre-normalized/recentered local rational Bézier edge curves, topological
/// grid vertex IDs, and an exact `ExactRat` projective edge-collapse proof.
#[derive(Clone, Debug, PartialEq)]
pub struct ExactBoundarySegment {
    /// Ordered knot vertices `(u, v)` in `A`'s domain (`span_degrees.len() + 1` entries).
    pub knots_a: Vec<(f64, f64)>,
    /// Corresponding exact `phi(u, v)` vertices `(s, t)` in `B`'s domain.
    pub knots_b: Vec<(f64, f64)>,
    /// Exact Bézier degree along each sub-span of this boundary segment.
    pub span_degrees: Vec<usize>,
    /// Pre-normalized, origin-recentered rational Bézier boundary curves for each sub-span,
    /// oriented in the segment's travel direction (`s ∈ [0, 1]`) so sampling evaluates the
    /// owning exact span in local coordinates without subnormal underflow or translation loss.
    pub span_curves: Vec<ExactSpanCurve>,
    /// Exact grid vertex index `(iu, iv)` at the start of this segment (normalized across
    /// identified periodic seams) for exact topological stitching.
    pub start_vertex: (usize, usize),
    /// Exact grid vertex index `(iu, iv)` at the end of this segment.
    pub end_vertex: (usize, usize),
    /// Directed grid orientation (`0`: `+u`, `1`: `+v`, `2`: `-u`, `3`: `-v`), always
    /// oriented CCW with the coincident interior on the segment's left so 4-valent pinch
    /// vertices pair half-edges uniquely by incident coincident sector (`(in_dir + 1) % 4`).
    pub grid_dir: u8,
    /// `true` ONLY when every homogeneous control point along this boundary segment is proved
    /// projectively identical in `ExactRat` (zero tolerance, zero finite-probe blind spots).
    pub exact_collapsed: bool,
}

/// The certified coincidence analysis of two exact B-spline surfaces under an explicit affine map.
#[derive(Clone, Debug)]
#[allow(clippy::struct_excessive_bools)]
pub struct CertifiedCoincidence {
    /// Proved affine parameter map `phi: A -> B`.
    pub map: AffineMap,
    /// Common u breakpoints covering the overlap `[U0, U1]` in `A`'s coordinates (`M + 1` entries).
    pub u_grid: Vec<f64>,
    /// Common v breakpoints covering the overlap `[V0, V1]` in `A`'s coordinates (`N + 1` entries).
    pub v_grid: Vec<f64>,
    /// Cell verdicts `cells[i][j]` for `i in 0..M`, `j in 0..N`.
    pub cells: Vec<Vec<CellVerdict>>,
    /// Whether the overlap covers all of `A`'s domain.
    pub covers_all_a: bool,
    /// Whether the overlap covers all of `B`'s domain.
    pub covers_all_b: bool,
    /// Whether every cell of the overlap grid is `CellVerdict::Identical`.
    pub all_overlap_identical: bool,
    /// Whether every cell of the overlap grid is either `Identical` or `GraphPeelApart`.
    pub all_overlap_resolved: bool,
    /// Whether a single globally-univalent projection `pi_d` over `A U B_remapped` with
    /// `pi_d(A) == pi_d(B o phi)` on the overlap was certified (meaning off-diagonal cells
    /// `(i1, j1) != (i2, j2)` and overhangs are provably disjoint).
    pub has_global_projection: bool,
    /// Whether the overhanging regions outside the overlap cannot intersect (either one patch is
    /// wholly inside the overlap, union global univalence holds over a shared projection plane,
    /// or every overhanging piece pair has disjoint bounding boxes).
    pub overhangs_disjoint: bool,
    /// Exact `ExactRat` grid, boundary, and cell payload (populated whenever `exact_certify_with_map`
    /// runs, guaranteed present from [`certify_bspline_coincidence_exact`]).
    exact_data: Option<Box<ExactCertData>>,
}

impl CertifiedCoincidence {
    /// Whether the entire patch pair is completely resolved by certified coincidence + proved
    /// separation (no general subdivision needed for this pair).
    #[must_use]
    pub fn fully_resolved(&self) -> bool {
        self.all_overlap_resolved && self.overhangs_disjoint
    }

    /// Whether the pair is wholly coincident for `Surface::base_coincidence_check`:
    /// - When `whole_surface` is `true`, BOTH domains must be fully covered and every cell
    ///   `Identical`.
    /// - When `whole_surface` is `false`, EVERY overlap cell must be `Identical` (never partial
    ///   coincidence with a peel line!) and overhanging parts must not produce other crossings.
    #[must_use]
    pub fn qualifies_as_full_coincidence(&self, whole_surface: bool) -> bool {
        if !self.all_overlap_identical {
            return false;
        }
        if whole_surface {
            self.covers_all_a && self.covers_all_b
        } else {
            self.overhangs_disjoint
        }
    }

    /// Extracts maximal counterclockwise rectilinear boundary segments of the union of
    /// `CellVerdict::Identical` cells in `A`'s `(u, v)` coordinates. Internal joins between two
    /// coincident cells cancel; peel lines between an `Identical` cell and a non-`Identical`
    /// cell are preserved.
    #[must_use]
    pub fn boundary_segments(&self) -> Vec<GridSegment> {
        extract_coincident_boundary_segments(&self.u_grid, &self.v_grid, &self.cells)
    }

    /// Checks that EVERY exact grid breakpoint on `A` AND its exact `ExactRat` image on `B` remain
    /// strictly ordered finite `f64` values (no collapsed spans on either surface).
    #[must_use]
    pub fn exact_grids_f64_strictly_ordered(&self) -> bool {
        self.u_grid.windows(2).all(|w| matches!(w, [a, b] if a < b))
            && self.v_grid.windows(2).all(|w| matches!(w, [a, b] if a < b))
            && self
                .exact_data
                .as_deref()
                .is_some_and(ExactCertData::b_grid_f64_strictly_ordered)
    }

    /// Emits exact counterclockwise boundary segments of the `Identical` region with exact
    /// `ExactRat`-computed `A` and `B` vertices, local rational Bézier span curves, topological
    /// vertex IDs, exact `ExactRat` projective edge-collapse proofs, and per-span degrees.
    #[must_use]
    pub fn exact_boundary_segments(&self) -> Option<Vec<ExactBoundarySegment>> {
        self.exact_boundary_segments_with_closed([false, false])
    }

    /// Like [`Self::exact_boundary_segments`], explicitly canceling identified periodic seams
    /// along axes flagged in `closed_a` ONLY after proving exact one-sided edge agreement in
    /// `ExactRat` across the seam.
    #[must_use]
    pub fn exact_boundary_segments_with_closed(
        &self,
        closed_a: [bool; 2],
    ) -> Option<Vec<ExactBoundarySegment>> {
        self.exact_data
            .as_deref()?
            .exact_boundary_segments(&self.cells, closed_a)
    }

    /// Independently verifies inside `ExactRat` on the untouched original control nets of BOTH
    /// `A` and `B` that `(ua, va)` lies strictly inside an exact Bézier piece of `A`, `(ub, vb)`
    /// lies strictly inside an exact Bézier piece of `B`, and BOTH exact evaluations `A(ua, va)`
    /// and `B(ub, vb)` agree with `p_out` within `axis_tol[k]` per axis and `max_l2_err` in L2
    /// norm. Never relies on floating-point `Piece` copies.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn verify_exact_uv_point(
        &self,
        p_out: [f64; 3],
        ua: f64,
        va: f64,
        ub: f64,
        vb: f64,
        axis_tol: [f64; 3],
        max_l2_err: f64,
    ) -> bool {
        self.exact_data
            .as_deref()
            .is_some_and(|ed| ed.verify_exact_uv_point(p_out, ua, va, ub, vb, axis_tol, max_l2_err))
    }
}

impl AffineMap {
    /// Whether the map keeps the parameters' orientation: its Jacobian's determinant, `au av`
    /// without the swap and `-au av` with it, is positive. Where `A = B o phi`, `A`'s normal
    /// `A_u x A_v` is that determinant times `B`'s `B_s x B_t`, so it runs `B`'s way exactly when
    /// this holds.
    #[must_use]
    pub fn keeps_orientation(&self) -> bool {
        (self.au * self.av > 0.0) != self.swap_uv
    }

    /// Applies `phi(u, v) -> (s, t)` in `B`'s parameter space.
    #[must_use]
    pub fn apply(&self, u: f64, v: f64) -> (f64, f64) {
        if self.swap_uv {
            (self.av * v + self.bv, self.au * u + self.bu)
        } else {
            (self.au * u + self.bu, self.av * v + self.bv)
        }
    }

    /// Applies `phi(u, v)` and clamps tiny floating-point endpoint drift into `dom_b`.
    #[must_use]
    pub fn apply_clamped(&self, u: f64, v: f64, dom_b: [f64; 4]) -> (f64, f64) {
        let (s, t) = self.apply(u, v);
        (
            clamp_bounds(s, dom_b[0], dom_b[1]),
            clamp_bounds(t, dom_b[2], dom_b[3]),
        )
    }

    /// Pulls back `B`'s parameter coordinate corresponding to `A`'s `u`.
    #[must_use]
    fn inv_u(&self, x: f64) -> f64 {
        (x - self.bu) / self.au
    }

    /// Pulls back `B`'s parameter coordinate corresponding to `A`'s `v`.
    #[must_use]
    fn inv_v(&self, y: f64) -> f64 {
        (y - self.bv) / self.av
    }

    /// Pulls back `B`'s parameter rectangle `[ub0, ub1, vb0, vb1]` into `A`'s `(u, v)` coordinates.
    #[must_use]
    pub fn pullback_rect(&self, dom_b: [f64; 4]) -> Option<[f64; 4]> {
        if !(self.au.is_finite()
            && self.bu.is_finite()
            && self.av.is_finite()
            && self.bv.is_finite()
            && self.au != 0.0
            && self.av != 0.0)
        {
            return None;
        }
        let (bu_range, bv_range) = if self.swap_uv {
            ((dom_b[2], dom_b[3]), (dom_b[0], dom_b[1]))
        } else {
            ((dom_b[0], dom_b[1]), (dom_b[2], dom_b[3]))
        };
        let (ua, ub) = (self.inv_u(bu_range.0), self.inv_u(bu_range.1));
        let (va, vb) = (self.inv_v(bv_range.0), self.inv_v(bv_range.1));
        let (u0, u1) = if ua <= ub { (ua, ub) } else { (ub, ua) };
        let (v0, v1) = if va <= vb { (va, vb) } else { (vb, va) };
        if !(u0.is_finite()
            && u1.is_finite()
            && v0.is_finite()
            && v1.is_finite()
            && u0 < u1
            && v0 < v1)
        {
            return None;
        }
        Some([u0, u1, v0, v1])
    }

    /// Remaps one Bézier cell of `B` into `A`'s `(u, v)` chart via `phi^{-1}`: transposes if
    /// `swap_uv`, reverses control rows/cols for negative slopes, and pulls back `[u0, u1] x [v0, v1]`.
    /// Performs zero floating-point arithmetic on the control points themselves.
    #[must_use]
    pub fn remap_piece_b(&self, b: &BezCell) -> Option<BezCell> {
        let rect = self.pullback_rect([b.u0, b.u1, b.v0, b.v1])?;
        let (du, dv) = if self.swap_uv {
            (b.dv, b.du)
        } else {
            (b.du, b.dv)
        };
        let flip_u = self.au < 0.0;
        let flip_v = self.av < 0.0;
        let mut c = Vec::new();
        for i in 0..=du {
            let si = if flip_u { du - i } else { i };
            for j in 0..=dv {
                let sj = if flip_v { dv - j } else { j };
                let src = if self.swap_uv {
                    sj * (b.dv + 1) + si
                } else {
                    si * (b.dv + 1) + sj
                };
                c.push(*b.c.get(src)?);
            }
        }
        Some(BezCell {
            u0: rect[0],
            u1: rect[1],
            v0: rect[2],
            v1: rect[3],
            du,
            dv,
            c,
            err_xyz: b.err_xyz,
            err_w: b.err_w,
        })
    }

    /// Builds the exact affine map mapping `[u0, u1] x [v0, v1]` bijectively onto `dom_b` under
    /// one of the 8 dihedral orientations.
    #[must_use]
    fn dihedral_domain(
        dom_a: [f64; 4],
        dom_b: [f64; 4],
        swap_uv: bool,
        flip_u: bool,
        flip_v: bool,
    ) -> Option<Self> {
        let (ua0, ua1, va0, va1) = (dom_a[0], dom_a[1], dom_a[2], dom_a[3]);
        let (du_a, dv_a) = (ua1 - ua0, va1 - va0);
        if !(du_a > 0.0 && dv_a > 0.0) {
            return None;
        }
        let (target_u, target_v) = if swap_uv {
            ((dom_b[2], dom_b[3]), (dom_b[0], dom_b[1]))
        } else {
            ((dom_b[0], dom_b[1]), (dom_b[2], dom_b[3]))
        };
        let (tu0, tu1) = if flip_u {
            (target_u.1, target_u.0)
        } else {
            (target_u.0, target_u.1)
        };
        let (tv0, tv1) = if flip_v {
            (target_v.1, target_v.0)
        } else {
            (target_v.0, target_v.1)
        };
        let au = (tu1 - tu0) / du_a;
        let bu = tu0 - au * ua0;
        let av = (tv1 - tv0) / dv_a;
        let bv = tv0 - av * va0;
        if !(au.is_finite()
            && bu.is_finite()
            && av.is_finite()
            && bv.is_finite()
            && au != 0.0
            && av != 0.0)
        {
            return None;
        }
        Some(Self {
            swap_uv,
            au,
            bu,
            av,
            bv,
        })
    }
}

impl SurfaceNet {
    /// Builds a `SurfaceNet` from an NLib rational B-spline surface by exact Boehm knot-insertion
    /// decomposition into rational Bézier pieces (works for both clamped and unclamped knots).
    /// Returns `None` if degrees exceed `MAX_PATCH_DEGREE`, weights are non-positive, or knots
    /// are invalid.
    #[must_use]
    pub fn from_nurb(sur: &NurbSurface) -> Option<Self> {
        let (p, q) = sur.degrees();
        if p == 0 || q == 0 || p > MAX_PATCH_DEGREE || q > MAX_PATCH_DEGREE {
            return None;
        }
        let u_count = sur.n().checked_add(1)?;
        let v_count = sur.m().checked_add(1)?;
        let u_knots = sur.u_knots();
        let v_knots = sur.v_knots();
        if u_count <= p
            || v_count <= q
            || u_knots.len() != u_count.checked_add(p + 1)?
            || v_knots.len() != v_count.checked_add(q + 1)?
        {
            return None;
        }
        let rational = sur.is_rational();
        let mut rows_h: Vec<Vec<[f64; 4]>> = Vec::new();
        let mut flat_poles: Vec<[f64; 4]> = try_vec(u_count.checked_mul(v_count)?)?;
        for row in sur.rows() {
            if row.len() != v_count {
                return None;
            }
            let mut hrow = Vec::new();
            for c in row {
                let w = if rational && c.w != NOW { c.w } else { 1.0 };
                if !(w.is_finite()
                    && w > 0.0
                    && c.x.is_finite()
                    && c.y.is_finite()
                    && c.z.is_finite())
                {
                    return None;
                }
                let h = [c.x, c.y, c.z, w];
                hrow.push(h);
                flat_poles.push(h);
            }
            rows_h.push(hrow);
        }
        if rows_h.len() != u_count {
            return None;
        }
        let domain = [
            *u_knots.get(p)?,
            *u_knots.get(u_count)?,
            *v_knots.get(q)?,
            *v_knots.get(v_count)?,
        ];
        if !(domain[0] < domain[1] && domain[2] < domain[3]) {
            return None;
        }
        let all_unit_w = flat_poles.iter().all(|h| h[3] == 1.0);
        // Decompose along v for each u-row, then along u for each column of each v-span,
        // propagating outward rounding errors per coordinate and weight.
        let v_plan = AxisExtraction::new(v_knots, q, v_count)?;
        let u_plan = AxisExtraction::new(u_knots, p, u_count)?;
        let mut v_decomposed = try_vec(u_count)?;
        for row in rows_h {
            v_decomposed.push(v_plan.apply(row, 0.0, 0.0, all_unit_w)?);
        }
        let v_spans = v_decomposed.first().map_or(0, Vec::len);
        if v_spans == 0 {
            return None;
        }
        let mut pieces = Vec::new();
        for s in 0..v_spans {
            let v_span = v_decomposed.first()?.get(s)?;
            let mut columns = Vec::new();
            for j in 0..=q {
                let mut col = Vec::new();
                let mut col_err_xyz = 0.0_f64;
                let mut col_err_w = 0.0_f64;
                for row in &v_decomposed {
                    let span = row.get(s)?;
                    col.push(*span.points.get(j)?);
                    col_err_xyz = col_err_xyz.max(span.err_xyz);
                    col_err_w = col_err_w.max(span.err_w);
                }
                columns.push(u_plan.apply(col, col_err_xyz, col_err_w, all_unit_w)?);
            }
            let u_spans = columns.first().map_or(0, Vec::len);
            for r in 0..u_spans {
                let u_span = columns.first()?.get(r)?;
                let mut c = Vec::new();
                let mut err_xyz = 0.0_f64;
                let mut err_w = 0.0_f64;
                for i in 0..=p {
                    for col in &columns {
                        let span = col.get(r)?;
                        c.push(*span.points.get(i)?);
                        err_xyz = err_xyz.max(span.err_xyz);
                        err_w = err_w.max(span.err_w);
                    }
                }
                pieces.push(BezCell {
                    u0: u_span.t0,
                    u1: u_span.t1,
                    v0: v_span.t0,
                    v1: v_span.t1,
                    du: p,
                    dv: q,
                    c,
                    err_xyz,
                    err_w,
                });
            }
        }
        Some(Self {
            u_degree: p,
            v_degree: q,
            u_knots: u_knots.to_vec(),
            v_knots: v_knots.to_vec(),
            domain,
            pieces,
            raw_net: Some(RawBSplineNet {
                u_degree: p,
                v_degree: q,
                u_count,
                v_count,
                u_knots: u_knots.to_vec(),
                v_knots: v_knots.to_vec(),
                poles: RawPoles::Homogeneous(flat_poles),
                clip_domain: None,
            }),
        })
    }

    /// Builds a `SurfaceNet` from untouched original homogeneous B-spline control poles, optional
    /// exact domain clip (`clip_domain` applied inside `ExactRat` with zero float `split_srf`),
    /// and pre-decomposed Bézier pieces.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn from_exact_homogeneous_restricted(
        u_degree: usize,
        v_degree: usize,
        u_count: usize,
        v_count: usize,
        u_knots: Vec<f64>,
        v_knots: Vec<f64>,
        raw_poles: Vec<[f64; 4]>,
        clip_domain: Option<[f64; 4]>,
        domain: [f64; 4],
        pieces: Vec<BezCell>,
    ) -> Option<Self> {
        if u_degree == 0
            || v_degree == 0
            || u_degree > MAX_PATCH_DEGREE
            || v_degree > MAX_PATCH_DEGREE
            || u_count <= u_degree
            || v_count <= v_degree
            || u_knots.len() != u_count.checked_add(u_degree + 1)?
            || v_knots.len() != v_count.checked_add(v_degree + 1)?
            || pieces.is_empty()
            || !(domain[0].is_finite()
                && domain[1].is_finite()
                && domain[2].is_finite()
                && domain[3].is_finite()
                && domain[0] < domain[1]
                && domain[2] < domain[3])
            || raw_poles.len() != u_count.checked_mul(v_count)?
            || !u_knots.iter().all(|k| k.is_finite())
            || !v_knots.iter().all(|k| k.is_finite())
            || !raw_poles.iter().all(|h| {
                h[0].is_finite()
                    && h[1].is_finite()
                    && h[2].is_finite()
                    && h[3].is_finite()
                    && h[3] > 0.0
            })
        {
            return None;
        }
        Some(Self {
            u_degree,
            v_degree,
            u_knots: u_knots.clone(),
            v_knots: v_knots.clone(),
            domain,
            pieces,
            raw_net: Some(RawBSplineNet {
                u_degree,
                v_degree,
                u_count,
                v_count,
                u_knots,
                v_knots,
                poles: RawPoles::Homogeneous(raw_poles),
                clip_domain,
            }),
        })
    }

    /// Builds a `SurfaceNet` from exact Cartesian control poles plus optional positive weights
    /// (converted to homogeneous `[x*w, y*w, z*w, w]` inside `ExactRat` with zero floating-point
    /// rounding) and pre-decomposed Bézier pieces.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn from_cartesian_patch_and_pieces(
        u_degree: usize,
        v_degree: usize,
        u_count: usize,
        v_count: usize,
        u_knots: Vec<f64>,
        v_knots: Vec<f64>,
        poles: Vec<[f64; 3]>,
        weights: Option<Vec<f64>>,
        domain: [f64; 4],
        pieces: Vec<BezCell>,
    ) -> Option<Self> {
        let expected_len = u_count.checked_mul(v_count)?;
        if u_degree == 0
            || v_degree == 0
            || u_degree > MAX_PATCH_DEGREE
            || v_degree > MAX_PATCH_DEGREE
            || u_count <= u_degree
            || v_count <= v_degree
            || u_knots.len() != u_count.checked_add(u_degree + 1)?
            || v_knots.len() != v_count.checked_add(v_degree + 1)?
            || pieces.is_empty()
            || !(domain[0].is_finite()
                && domain[1].is_finite()
                && domain[2].is_finite()
                && domain[3].is_finite()
                && domain[0] < domain[1]
                && domain[2] < domain[3])
            || poles.len() != expected_len
            || !u_knots.iter().all(|k| k.is_finite())
            || !v_knots.iter().all(|k| k.is_finite())
            || !poles
                .iter()
                .all(|p| p[0].is_finite() && p[1].is_finite() && p[2].is_finite())
        {
            return None;
        }
        if let Some(ws) = &weights {
            if ws.len() != expected_len || !ws.iter().all(|&w| w.is_finite() && w > 0.0) {
                return None;
            }
        }
        Some(Self {
            u_degree,
            v_degree,
            u_knots: u_knots.clone(),
            v_knots: v_knots.clone(),
            domain,
            pieces,
            raw_net: Some(RawBSplineNet {
                u_degree,
                v_degree,
                u_count,
                v_count,
                u_knots,
                v_knots,
                poles: RawPoles::Cartesian { poles, weights },
                clip_domain: None,
            }),
        })
    }

    /// Builds a `SurfaceNet` from raw input homogeneous B-spline control poles plus pre-decomposed
    /// Bézier pieces.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn from_raw_and_pieces(
        u_degree: usize,
        v_degree: usize,
        u_count: usize,
        v_count: usize,
        u_knots: Vec<f64>,
        v_knots: Vec<f64>,
        raw_poles: Vec<[f64; 4]>,
        domain: [f64; 4],
        pieces: Vec<BezCell>,
    ) -> Option<Self> {
        Self::from_exact_homogeneous_restricted(
            u_degree, v_degree, u_count, v_count, u_knots, v_knots, raw_poles, None, domain, pieces,
        )
    }

    /// Builds a `SurfaceNet` from pre-decomposed rational Bézier pieces.
    /// Exact coincidence can use these pieces as the definition only when both
    /// rounding-error bounds are zero on every cell.
    #[must_use]
    pub fn from_pieces(
        u_degree: usize,
        v_degree: usize,
        u_knots: Vec<f64>,
        v_knots: Vec<f64>,
        domain: [f64; 4],
        pieces: Vec<BezCell>,
    ) -> Option<Self> {
        if u_degree == 0
            || v_degree == 0
            || u_degree > MAX_PATCH_DEGREE
            || v_degree > MAX_PATCH_DEGREE
            || pieces.is_empty()
            || !(domain[0] < domain[1] && domain[2] < domain[3])
        {
            return None;
        }
        Some(Self {
            u_degree,
            v_degree,
            u_knots,
            v_knots,
            domain,
            pieces,
            raw_net: None,
        })
    }

    /// Restricts this `SurfaceNet` to a sub-rectangle `dom = [u0, u1, v0, v1]` (clamped to
    /// `self.domain`). Every overlapping Bézier span with strictly positive overlap width
    /// (`cu1 > cu0 && cv1 > cv0`) MUST be covered — zero positive-width slivers are ever omitted.
    ///
    /// When `outward_source` is `true`, restriction parameters are rounded outward so the returned
    /// pieces cover a superset of `[u0, u1] x [v0, v1]`; when `false`, they are rounded inward so
    /// every returned piece lies strictly inside `self`.
    #[must_use]
    pub fn restrict_to_domain(&self, dom: [f64; 4]) -> Option<Self> {
        self.restrict_to_domain_directed(dom, true)
    }

    fn restrict_to_domain_directed(&self, dom: [f64; 4], outward_source: bool) -> Option<Self> {
        let u0 = dom[0].max(self.domain[0]);
        let u1 = dom[1].min(self.domain[1]);
        let v0 = dom[2].max(self.domain[2]);
        let v1 = dom[3].min(self.domain[3]);
        if !(u0.is_finite()
            && u1.is_finite()
            && v0.is_finite()
            && v1.is_finite()
            && u0 < u1
            && v0 < v1)
        {
            return None;
        }
        let mut pieces = Vec::new();
        for p in &self.pieces {
            let cu0 = p.u0.max(u0);
            let cu1 = p.u1.min(u1);
            let cv0 = p.v0.max(v0);
            let cv1 = p.v1.min(v1);
            // Strictly cover EVERY positive-width overlap (never drop narrow slivers!).
            if cu1 > cu0 && cv1 > cv0 {
                let restricted = if outward_source {
                    restrict_cell_outward(p, cu0, cu1, cv0, cv1)?
                } else {
                    restrict_cell_inward(p, cu0, cu1, cv0, cv1)?
                };
                pieces.push(restricted);
            }
        }
        if pieces.is_empty() {
            return None;
        }
        let domain = [u0, u1, v0, v1];
        let mut raw_net = self.raw_net.clone();
        if let Some(raw) = &mut raw_net {
            // The floating-point pieces are enclosures, not the control net of
            // the original surface restricted at the requested endpoints.
            // Keep the definition and repeat this clip in exact arithmetic.
            if raw
                .clip_domain
                .is_some_and(|clip| u0 < clip[0] || u1 > clip[1] || v0 < clip[2] || v1 > clip[3])
            {
                return None;
            }
            raw.clip_domain = Some(domain);
        }
        Some(Self {
            u_degree: self.u_degree,
            v_degree: self.v_degree,
            u_knots: self.u_knots.clone(),
            v_knots: self.v_knots.clone(),
            domain,
            pieces,
            raw_net,
        })
    }

    /// Evaluates `(point, dS/du, dS/dv)` in surface knot coordinates at `(u, v)`.
    #[must_use]
    fn eval_with_derivs(&self, u: f64, v: f64) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
        let piece = find_piece_at(&self.pieces, u, v)?;
        let (du, dv) = (piece.u1 - piece.u0, piece.v1 - piece.v0);
        if !(du > 0.0 && dv > 0.0) {
            return None;
        }
        let s = clamp_bounds((u - piece.u0) / du, 0.0, 1.0);
        let t = clamp_bounds((v - piece.v0) / dv, 0.0, 1.0);
        let (p, ds, dt) = eval_bez_cell(piece, s, t)?;
        Some((p, scale3(ds, 1.0 / du), scale3(dt, 1.0 / dv)))
    }
}

/// Top-level certified exact B-spline coincidence entry point.
///
/// Returns `Some(CertifiedCoincidence)` ONLY when an explicit affine map `phi` is found and at
/// least one common knot-grid cell is algebraically proved identical (`X_A W_B - X_B W_A == 0`
/// literally in exact `ExactRat` arithmetic — floating-point filters only disprove zero and never
/// certify identity). Returns `None` if no exact coincidence is proved.
#[must_use]
pub fn certify_bspline_coincidence(a: &SurfaceNet, b: &SurfaceNet) -> Option<CertifiedCoincidence> {
    certify_bspline_coincidence_inner(a, b, true, None, None)
}

/// Variant of [`certify_bspline_coincidence`] that always populates exact `ExactRat` boundary
/// segments, exact projective edge-collapse proofs, and exact unresolved cell restrictions (used
/// by `solidcore-ssi`).
#[must_use]
pub fn certify_bspline_coincidence_exact(
    a: &SurfaceNet,
    b: &SurfaceNet,
) -> Option<CertifiedCoincidence> {
    certify_bspline_coincidence_inner(a, b, false, None, None)
}

/// A deferred map cannot qualify as full, but it can be an earlier partial
/// match. Preserve the original first-match result before releasing a later
/// full positive. For a later negative the public P8 boolean is unchanged.
fn p8_restore_prefix<M, T>(
    candidate: T,
    qualifies: bool,
    deferred: &[M],
    exact: impl FnMut(&M) -> Option<T>,
) -> T {
    if qualifies {
        deferred.iter().find_map(exact).unwrap_or(candidate)
    } else {
        candidate
    }
}

fn certify_bspline_coincidence_inner(
    a: &SurfaceNet,
    b: &SurfaceNet,
    allow_structural_shortcut: bool,
    p8_whole_surface: Option<bool>,
    question: Option<&BooleanQuestion<'_>>,
) -> Option<CertifiedCoincidence> {
    // Stage 0: Instant exact structural match directly on raw B-spline control nets (zero Boehm
    // decomposition; handles clones, dihedral orientations, affine knot remaps, and arbitrary
    // positive weight gauges including `2^+-600`).
    if allow_structural_shortcut {
        if let (Some(raw_a), Some(raw_b)) = (&a.raw_net, &b.raw_net) {
            if let Some(cert) = exact_structural_full_coincidence(raw_a, raw_b) {
                return Some(cert);
            }
        }
    }

    // Fast bounding-box disprove when Euclidean bounds are finite (skip disprove on extreme
    // homogeneous gauges where `x / w` might underflow/overflow; exact `ExactRat` handles them).
    // The same per-piece bounds feed the Stage 2 probe filter. Keep them for
    // P8 while computing the net hull (all are derived from these exact
    // pieces, not a geometry result cached across either call or edit).
    let mut box_a = p8_whole_surface.and_then(|_| try_vec(a.pieces.len()));
    let mut box_b = p8_whole_surface.and_then(|_| try_vec(b.pieces.len()));
    let fp_boxes = net_bounds_with(&a.pieces, |b| {
        if let Some(cached) = &mut box_a {
            cached.push(b);
        }
    })
    .zip(net_bounds_with(&b.pieces, |b| {
        if let Some(cached) = &mut box_b {
            cached.push(b);
        }
    }));
    let (mag, pad) = if let Some(((box_a, mag_a), (box_b, mag_b))) = fp_boxes {
        let mag = mag_a.max(mag_b);
        let pad = 1024.0 * f64::EPSILON * mag.max(1.0);
        if boxes_disjoint(&box_a, &box_b, pad) {
            return None;
        }
        (mag, pad)
    } else {
        (1.0, 0.0)
    };

    let dom_a_ex = [
        ExactRat::from_f64(a.domain[0])?,
        ExactRat::from_f64(a.domain[1])?,
        ExactRat::from_f64(a.domain[2])?,
        ExactRat::from_f64(a.domain[3])?,
    ];
    let dom_b_ex = [
        ExactRat::from_f64(b.domain[0])?,
        ExactRat::from_f64(b.domain[1])?,
        ExactRat::from_f64(b.domain[2])?,
        ExactRat::from_f64(b.domain[3])?,
    ];

    // Lazily constructed exact `ExactNet`s (only built if at least one candidate survives the fast
    // floating-point disprove filter).
    let mut exact_pair: Option<(ExactNet, ExactNet)> = None;
    let never = || false;
    let uncounted = |_: u64| {};
    let work = ExactWork {
        left: core::cell::Cell::new(question.map_or(usize::MAX, |q| q.budget)),
        cancelled: question.map_or(&never, |q| q.cancelled),
        stopped: question.map_or(&never, |q| q.stopped),
        direction_tests: question.map_or(&uncounted, |q| q.direction_tests),
    };
    // The boolean's question is whether every cell is identical, so the first cell that is not
    // answers it. The other callers keep the whole proof: surface intersection wants the
    // partial-coincidence map of every cell, and Midsurface the first candidate map as before.
    let stop_at_mismatch = question.is_some();
    let witness_knots = if question.is_some() {
        MAX_RAW_WITNESS_KNOTS_BOOLEAN
    } else {
        MAX_RAW_WITNESS_KNOTS
    };
    let mut exact = |cand: &ExactAffineMap| -> Option<CertifiedCoincidence> {
        if exact_pair.is_none() {
            // Decomposing the nets exactly is exact work too: one charge per piece, before it.
            work.charge(a.pieces.len().checked_add(b.pieces.len())?)?;
            let ex_a = ExactNet::from_surface_net(a, &work)?;
            let ex_b = ExactNet::from_surface_net(b, &work)?;
            exact_pair = Some((ex_a, ex_b));
        }
        let (ex_a, ex_b) = exact_pair.as_ref()?;
        // The per-cell floating disprove is sound only where the floating boxes were finite
        // (the same condition `fp_grid_disproves` needs).
        let fp = fp_boxes.is_some().then_some((b, pad));
        exact_certify_with_map(a, ex_a, ex_b, cand, fp, &work, stop_at_mismatch)
    };
    let fp_grid_disproves = |cand: &ExactAffineMap| {
        fp_boxes.is_some()
            && cand
                .to_f64_map()
                .is_some_and(|m| fp_map_definitely_not_identical(a, b, m, pad))
    };
    let raw_p8_pair = p8_whole_surface.and_then(|_| a.raw_net.as_ref().zip(b.raw_net.as_ref()));
    let corner_intervals = raw_p8_pair.and_then(|(ra, rb)| {
        clamped_corner_intervals(ra, a.domain).zip(clamped_corner_intervals(rb, b.domain))
    });
    let mut deferred = Vec::new();
    let mut try_exact = |cand: &ExactAffineMap,
                         direct: Option<(bool, bool, bool)>|
     -> Option<CertifiedCoincidence> {
        work.go_on()?;
        if let (Some((ra, rb)), Some((swap, fu, fv))) = (raw_p8_pair, direct) {
            if corner_intervals
                .as_ref()
                .is_some_and(|(a, b)| dihedral_corner_mismatch(a, b, swap, fu, fv))
                || raw_dihedral_fp_mismatch(ra, rb, swap, fu, fv, witness_knots)
            {
                // This point excludes full identity, but not partial identity.
                // Defer before the old per-map floating grid/preprocessing.
                deferred.push((cand.clone(), true));
                return None;
            }
        }
        if fp_grid_disproves(cand) {
            return None;
        }
        if raw_p8_pair.is_some_and(|(ra, rb)| {
            raw_map_has_point_mismatch(ra, rb, cand, &dom_a_ex, &dom_b_ex, witness_knots)
                == Some(true)
        }) || (p8_whole_surface.is_some()
            && fp_boxes.is_some()
            && cand
                .to_f64_map()
                .is_some_and(|m| fp_map_has_point_mismatch(a, b, m, pad)))
        {
            deferred.push((cand.clone(), false));
            return None;
        }
        let cert = exact(cand)?;
        let full = p8_whole_surface.is_some_and(|whole| cert.qualifies_as_full_coincidence(whole));
        Some(p8_restore_prefix(
            cert,
            full,
            &deferred,
            |(previous, grid_not_checked)| {
                // Restore the original order and the original floating prefilter
                // if a later full match would otherwise hide an earlier partial one.
                if *grid_not_checked && fp_grid_disproves(previous) {
                    return None;
                }
                exact(previous)
            },
        ))
    };

    // Stage 1: Direct exact affine candidates in `ExactRat` (zero numerical inversion).
    let mut seen_exact: Vec<ExactAffineMap> = Vec::new();
    for swap_uv in [false, true] {
        for flip_u in [false, true] {
            for flip_v in [false, true] {
                if let Some(m) =
                    ExactAffineMap::dihedral_domain(&dom_a_ex, &dom_b_ex, swap_uv, flip_u, flip_v)
                {
                    if !seen_exact.contains(&m) {
                        seen_exact.push(m.clone());
                        if let Some(cert) = try_exact(&m, Some((swap_uv, flip_u, flip_v))) {
                            return Some(cert);
                        }
                    }
                }
            }
        }
    }
    for swap_uv in [false, true] {
        let m = ExactAffineMap::identity(swap_uv);
        if !seen_exact.contains(&m) {
            seen_exact.push(m.clone());
            if let Some(cert) = try_exact(&m, None) {
                return Some(cert);
            }
        }
    }

    // Stage 2: Propose affine sub-patch candidates via normal-cone-filtered local Gauss-Newton
    // and Jacobian factorization (propose-only; every candidate MUST still pass exact `ExactRat`
    // certification!).
    if fp_boxes.is_some() {
        let proposed = propose_subpatch_maps(a, b, mag, pad, [box_a.as_deref(), box_b.as_deref()]);
        for map_fp in proposed {
            for m_ex in [
                ExactAffineMap::rationalize_f64_map(&map_fp),
                ExactAffineMap::from_f64_map(&map_fp),
            ]
            .into_iter()
            .flatten()
            {
                if !seen_exact.contains(&m_ex) {
                    seen_exact.push(m_ex.clone());
                    if let Some(cert) = try_exact(&m_ex, None) {
                        return Some(cert);
                    }
                }
            }
        }
    }

    None
}

/// Fast floating-point disprove-only filter: returns `true` ONLY when every overlapping cell is
/// provably nonzero (outside a conservative outward tolerance) so exact `ExactRat` verification
/// can be skipped on clearly non-coincident pairs. Never certifies identity!
fn fp_map_definitely_not_identical(
    a: &SurfaceNet,
    b: &SurfaceNet,
    map: AffineMap,
    pad: f64,
) -> bool {
    let Some(rect_b) = map.pullback_rect(b.domain) else {
        return true;
    };
    let u0 = a.domain[0].max(rect_b[0]);
    let u1 = a.domain[1].min(rect_b[1]);
    let v0 = a.domain[2].max(rect_b[2]);
    let v1 = a.domain[3].min(rect_b[3]);
    if !(u0 < u1 && v0 < v1) {
        return true;
    }
    let b_remapped: Option<Vec<BezCell>> = b.pieces.iter().map(|p| map.remap_piece_b(p)).collect();
    let Some(b_remapped) = b_remapped else {
        return false;
    };
    let u_eps = knot_merge_eps(u0, u1);
    let v_eps = knot_merge_eps(v0, v1);
    let (u_grid, u_merged) = build_common_grid_checked(u0, u1, &a.pieces, &b_remapped, true, u_eps);
    let (v_grid, v_merged) =
        build_common_grid_checked(v0, v1, &a.pieces, &b_remapped, false, v_eps);
    // If the floating knot grid dropped or merged ANY distinct breakpoint (e.g. a narrow
    // `2^-48` exact strip), treat the floating prefilter as inconclusive so `ExactRat`
    // inspects the unmerged exact grid instead of falsely erasing a genuine exact strip.
    if u_merged || v_merged {
        return false;
    }
    let (Some(mu), Some(nv)) = (u_grid.len().checked_sub(1), v_grid.len().checked_sub(1)) else {
        return false;
    };
    if mu == 0 || nv == 0 || mu.saturating_mul(nv) > MAX_GRID_CELLS {
        return false;
    }
    for i in 0..mu {
        let (Some(&cu0), Some(&cu1)) = (u_grid.get(i), u_grid.get(i + 1)) else {
            return false;
        };
        let um = 0.5 * (cu0 + cu1);
        for j in 0..nv {
            let (Some(&cv0), Some(&cv1)) = (v_grid.get(j), v_grid.get(j + 1)) else {
                return false;
            };
            let vm = 0.5 * (cv0 + cv1);
            if !fp_cell_clearly_apart(&a.pieces, &b_remapped, um, vm, pad) {
                return false;
            }
        }
    }
    true
}

/// Whether `map` provably fails exact identity at one point of the overlap: a few probes of
/// `a` and of `b` through `map`, evaluated on the Bezier pieces in floating point, at least one
/// farther apart than [`fp_map_definitely_not_identical`]'s conservative tolerance. Exact
/// identity on the overlap puts every probe pair within rounding of each other, so a pair past
/// that tolerance excludes whole identity (not partial identity: the caller defers the map as it
/// does for [`raw_map_has_point_mismatch`]). Unlike that witness it has no knot or degree limit,
/// so a densely knotted fitted surface (a loft through scanned sections) is excluded here
/// instead of costing the exact grid. `false` when nothing could be compared.
fn fp_map_has_point_mismatch(a: &SurfaceNet, b: &SurfaceNet, map: AffineMap, pad: f64) -> bool {
    let Some(rect_b) = map.pullback_rect(b.domain) else {
        return false;
    };
    let u0 = a.domain[0].max(rect_b[0]);
    let u1 = a.domain[1].min(rect_b[1]);
    let v0 = a.domain[2].max(rect_b[2]);
    let v1 = a.domain[3].min(rect_b[3]);
    if !(u0 < u1 && v0 < v1) {
        return false;
    }
    let b_remapped: Option<Vec<BezCell>> = b.pieces.iter().map(|p| map.remap_piece_b(p)).collect();
    let Some(b_remapped) = b_remapped else {
        return false;
    };
    let probes = [(0.5, 0.5), (0.25, 0.75), (0.75, 0.25), (0.375, 0.125)];
    probes.into_iter().any(|(fu, fv)| {
        let u = u0 + fu * (u1 - u0);
        let v = v0 + fv * (v1 - v0);
        let (Some(pa), Some(pb)) = (
            find_piece_at(&a.pieces, u, v),
            find_piece_at(&b_remapped, u, v),
        ) else {
            return false;
        };
        let (Some((_, ma)), Some((_, mb))) = (cell_bounds(pa), cell_bounds(pb)) else {
            return false;
        };
        let (Some(qa), Some(qb)) = (eval_cell_at_uv(pa, u, v), eval_cell_at_uv(pb, u, v)) else {
            return false;
        };
        let tol = 1e-6 * ma.max(mb).max(1.0) + pad;
        norm3(sub3(qa, qb)) > tol
    })
}

/// Whether the common-grid cell around `(um, vm)` (a point inside it, in `A`'s chart) is
/// certainly NOT exactly identical: the pieces' boxes are apart, or their midpoints are farther
/// apart than a conservative floating tolerance. `false` means "cannot tell", never "identical".
/// `b_remapped` are `B`'s pieces already pulled back into `A`'s chart.
fn fp_cell_clearly_apart(
    a: &[BezCell],
    b_remapped: &[BezCell],
    um: f64,
    vm: f64,
    pad: f64,
) -> bool {
    let (Some(pa), Some(pb)) = (find_piece_at(a, um, vm), find_piece_at(b_remapped, um, vm)) else {
        return false;
    };
    let (Some((ba, ma)), Some((bb, mb))) = (cell_bounds(pa), cell_bounds(pb)) else {
        return false;
    };
    if boxes_disjoint(&ba, &bb, pad) {
        return true;
    }
    // Probe the midpoint; if the distance clearly exceeds a conservative floating tolerance,
    // this cell cannot be exact `Identical`.
    let (Some(qa), Some(qb)) = (eval_cell_at_uv(pa, um, vm), eval_cell_at_uv(pb, um, vm)) else {
        return false;
    };
    let tol = 1e-6 * ma.max(mb).max(1.0) + pad;
    norm3(sub3(qa, qb)) > tol
}

/// Convenience wrapper for `solidcore-kernel`'s `Surface::base_coincidence_check`.
///
/// Returns `Some(true)` ONLY when certified wholly coincident (see
/// [`CertifiedCoincidence::qualifies_as_full_coincidence`]). Returns `None` otherwise so callers
/// never confuse partial coincidence or tolerance proximity with exact whole-overlap identity.
#[must_use]
pub fn certify_nurbs_full_coincidence(
    a: &NurbSurface,
    b: &NurbSurface,
    whole_surface: bool,
) -> Option<bool> {
    full_coincidence_map(a, b, whole_surface, None).map(|_| true)
}

/// [`certify_nurbs_full_coincidence`] asked as the boolean's question ([`BooleanQuestion`]): it
/// stops at the first cell that is not identical, within [`MAX_EXACT_WORK`], and answers `None`
/// (not certified) once `cancelled` returns `true`, which it polls before each unit of exact work,
/// or `stopped`, which it asks inside a unit too ([`BooleanQuestion`]).
/// `direction_tests` is told how many directions the proof tests.
#[must_use]
pub fn certify_nurbs_full_coincidence_cancellable(
    a: &NurbSurface,
    b: &NurbSurface,
    whole_surface: bool,
    cancelled: &dyn Fn() -> bool,
    stopped: &dyn Fn() -> bool,
    direction_tests: &dyn Fn(u64),
) -> Option<bool> {
    let question = BooleanQuestion {
        cancelled,
        stopped,
        budget: MAX_EXACT_WORK,
        direction_tests,
    };
    full_coincidence_map(a, b, whole_surface, Some(&question)).map(|_| true)
}

/// [`certify_nurbs_full_coincidence`] with its proof's parameter map `phi: A -> B`
/// (`A = B o phi`): `Some` ONLY when certified wholly coincident, `None` otherwise.
#[must_use]
pub fn certify_nurbs_full_coincidence_map(
    a: &NurbSurface,
    b: &NurbSurface,
    whole_surface: bool,
) -> Option<AffineMap> {
    full_coincidence_map(a, b, whole_surface, None)
}

fn full_coincidence_map(
    a: &NurbSurface,
    b: &NurbSurface,
    whole_surface: bool,
    question: Option<&BooleanQuestion<'_>>,
) -> Option<AffineMap> {
    let net_a = SurfaceNet::from_nurb(a)?;
    let net_b = SurfaceNet::from_nurb(b)?;
    let cert =
        certify_bspline_coincidence_inner(&net_a, &net_b, true, Some(whole_surface), question)?;
    cert.qualifies_as_full_coincidence(whole_surface)
        .then_some(cert.map)
}

/// Maximum number of adaptive sub-cells explored by [`certify_nurbs_within_tolerance`].
const MAX_PROX_CELLS: usize = 8192;

/// Maximum subdivision depth per initial Bézier span in [`certify_nurbs_within_tolerance`].
const MAX_PROX_DEPTH: usize = 10;

/// Certified tolerance-proximity enclosure for two exact rational B-spline surfaces (strictly
/// separate from exact algebraic identity `Delta == 0`, and NEVER used for exact SSI
/// `RegionBoundary`).
///
/// Proves via an adaptive partition of `A`'s domain into axis-aligned sub-rectangles `R_m` and
/// explicit axis-aligned affine maps `psi_m: R_m -> B_span subset D_B` that on every `R_m`, the
/// exact Bernstein convex-hull upper bound on `sup_{(u, v) in R_m} ||A(u, v) - B(psi_m(u, v))||_2`
/// (including outward floating-point rounding) is at most `tol_3d`. Because every cell covers
/// `D_A` with a proved convex-hull upper bound (no sampling blind spots), an interior localized
/// bump exceeding `tol_3d` can never pass.
///
/// - When `whole_surface == true`: requires bidirectional Hausdorff coverage (`A -> B` AND `B -> A`)
///   matching all four domain corners within `tol_3d`.
/// - When `whole_surface == false`: certifies either bidirectional full-domain proximity or one
///   entire surface lying within `tol_3d` of the other.
///
/// Returns `Some(certified_upper_bound)` (`<= tol_3d`) ONLY on a complete proof; returns `None`
/// otherwise.
#[must_use]
pub fn certify_nurbs_within_tolerance(
    a: &NurbSurface,
    b: &NurbSurface,
    tol_3d: f64,
    whole_surface: bool,
) -> Option<f64> {
    if !(tol_3d.is_finite() && tol_3d > 0.0) {
        return None;
    }
    let net_a = SurfaceNet::from_nurb(a)?;
    let net_b = SurfaceNet::from_nurb(b)?;
    certify_nets_within_tolerance(&net_a, &net_b, tol_3d, whole_surface)
}

/// Core implementation of [`certify_nurbs_within_tolerance`] on prepared [`SurfaceNet`]s.
#[must_use]
pub fn certify_nets_within_tolerance(
    a: &SurfaceNet,
    b: &SurfaceNet,
    tol_3d: f64,
    whole_surface: bool,
) -> Option<f64> {
    if !(tol_3d.is_finite() && tol_3d > 0.0) {
        return None;
    }
    let (box_a, mag_a) = net_bounds(&a.pieces)?;
    let (box_b, mag_b) = net_bounds(&b.pieces)?;
    let mag = mag_a.max(mag_b);
    let pad = tol_3d + 1024.0 * f64::EPSILON * mag.max(1.0);
    if boxes_disjoint(&box_a, &box_b, pad) {
        return None;
    }

    // Check which of the 8 dihedral orientations match all four corners of `A` onto the four
    // corners of `B` within `tol_3d`.
    let corners_a = domain_corners(a)?;
    let corners_b = domain_corners(b)?;
    for swap_uv in [false, true] {
        for flip_u in [false, true] {
            for flip_v in [false, true] {
                if !corners_match_dihedral(&corners_a, &corners_b, swap_uv, flip_u, flip_v, tol_3d)
                {
                    continue;
                }
                let Some(map_ab) =
                    AffineMap::dihedral_domain(a.domain, b.domain, swap_uv, flip_u, flip_v)
                else {
                    continue;
                };
                let Some(bound_ab) =
                    certify_directed_proximity(a, b, map_ab, swap_uv, flip_u, flip_v, tol_3d, pad)
                else {
                    continue;
                };
                // Bidirectional check (`B -> A`) guarantees full mutual coverage over both domains.
                let inv_flip_u = if swap_uv { flip_v } else { flip_u };
                let inv_flip_v = if swap_uv { flip_u } else { flip_v };
                let Some(map_ba) =
                    AffineMap::dihedral_domain(b.domain, a.domain, swap_uv, inv_flip_u, inv_flip_v)
                else {
                    continue;
                };
                if let Some(bound_ba) = certify_directed_proximity(
                    b, a, map_ba, swap_uv, inv_flip_u, inv_flip_v, tol_3d, pad,
                ) {
                    return Some(bound_ab.max(bound_ba));
                }
            }
        }
    }

    // For `whole_surface == false`, also check if one entire surface lies within `tol_3d` of a
    // sub-region of the other: first try inverting the four corners directly (handles trimmed face
    // domains inside a larger surface), then Stage-2 Jacobian-proposed affine seeds.
    if !whole_surface {
        if let Some((map_ab, swap_uv, flip_u, flip_v)) =
            seed_map_from_four_corners(a, &corners_a, b, tol_3d, pad)
        {
            if let Some(bound_ab) =
                certify_directed_proximity(a, b, map_ab, swap_uv, flip_u, flip_v, tol_3d, pad)
            {
                return Some(bound_ab);
            }
        }
        if let Some((map_ba, swap_uv, flip_u, flip_v)) =
            seed_map_from_four_corners(b, &corners_b, a, tol_3d, pad)
        {
            if let Some(bound_ba) =
                certify_directed_proximity(b, a, map_ba, swap_uv, flip_u, flip_v, tol_3d, pad)
            {
                return Some(bound_ba);
            }
        }
        for map_ab in propose_subpatch_maps(a, b, mag, pad, [None; 2]) {
            let flip_u = map_ab.au < 0.0;
            let flip_v = map_ab.av < 0.0;
            if let Some(bound_ab) = certify_directed_proximity(
                a,
                b,
                map_ab,
                map_ab.swap_uv,
                flip_u,
                flip_v,
                tol_3d,
                pad,
            ) {
                return Some(bound_ab);
            }
        }
        for map_ba in propose_subpatch_maps(b, a, mag, pad, [None; 2]) {
            let flip_u = map_ba.au < 0.0;
            let flip_v = map_ba.av < 0.0;
            if let Some(bound_ba) = certify_directed_proximity(
                b,
                a,
                map_ba,
                map_ba.swap_uv,
                flip_u,
                flip_v,
                tol_3d,
                pad,
            ) {
                return Some(bound_ba);
            }
        }
    }

    None
}

/// Inverts all four corners of `a`'s domain onto `b` within `tol_3d` and infers the dihedral
/// orientation `(swap_uv, flip_u, flip_v)` and seed affine map `a -> b`. Fast-rejects on corner 0
/// if `a`'s corner is not within `tol_3d` of `b`.
fn seed_map_from_four_corners(
    a: &SurfaceNet,
    corners_a: &[[f64; 3]; 4],
    b: &SurfaceNet,
    tol_3d: f64,
    pad: f64,
) -> Option<(AffineMap, bool, bool, bool)> {
    let mut feet = [(0.0_f64, 0.0_f64); 4];
    for (p, slot) in corners_a.iter().zip(feet.iter_mut()) {
        *slot = find_foot_on_net(b, *p, tol_3d, pad)?;
    }
    let (f00, f10, f01, f11) = (feet[0], feet[1], feet[2], feet[3]);
    let du_s = 0.5 * ((f10.0 - f00.0) + (f11.0 - f01.0));
    let du_t = 0.5 * ((f10.1 - f00.1) + (f11.1 - f01.1));
    let dv_s = 0.5 * ((f01.0 - f00.0) + (f11.0 - f10.0));
    let dv_t = 0.5 * ((f01.1 - f00.1) + (f11.1 - f10.1));
    let (swap_uv, flip_u, flip_v) =
        if du_s.abs() > 4.0 * du_t.abs() && dv_t.abs() > 4.0 * dv_s.abs() {
            (false, du_s < 0.0, dv_t < 0.0)
        } else if du_t.abs() > 4.0 * du_s.abs() && dv_s.abs() > 4.0 * dv_t.abs() {
            (true, du_t < 0.0, dv_s < 0.0)
        } else {
            return None;
        };
    let (bu0, bu1, bv0, bv1) = if swap_uv {
        (
            0.5 * (f00.1 + f01.1),
            0.5 * (f10.1 + f11.1),
            0.5 * (f00.0 + f10.0),
            0.5 * (f01.0 + f11.0),
        )
    } else {
        (
            0.5 * (f00.0 + f01.0),
            0.5 * (f10.0 + f11.0),
            0.5 * (f00.1 + f10.1),
            0.5 * (f01.1 + f11.1),
        )
    };
    let du_a = a.domain[1] - a.domain[0];
    let dv_a = a.domain[3] - a.domain[2];
    if !(du_a > 0.0 && dv_a > 0.0) {
        return None;
    }
    let au = (bu1 - bu0) / du_a;
    let bu = bu0 - au * a.domain[0];
    let av = (bv1 - bv0) / dv_a;
    let bv = bv0 - av * a.domain[2];
    if !(au.is_finite()
        && bu.is_finite()
        && av.is_finite()
        && bv.is_finite()
        && au != 0.0
        && av != 0.0)
    {
        return None;
    }
    Some((
        AffineMap {
            swap_uv,
            au,
            bu,
            av,
            bv,
        },
        swap_uv,
        flip_u,
        flip_v,
    ))
}

/// Finds a foot `(u, v)` on `net` within `tol_3d` of `p` by checking only pieces whose padded
/// bounding box contains `p`.
fn find_foot_on_net(net: &SurfaceNet, p: [f64; 3], tol_3d: f64, pad: f64) -> Option<(f64, f64)> {
    for piece in &net.pieces {
        let Some((b, _)) = cell_bounds(piece) else {
            continue;
        };
        if p[0] < b[0] - pad
            || p[0] > b[3] + pad
            || p[1] < b[1] - pad
            || p[1] > b[4] + pad
            || p[2] < b[2] - pad
            || p[2] > b[5] + pad
        {
            continue;
        }
        if let Some(uv) = newton_on_piece(piece, p, tol_3d) {
            return Some(uv);
        }
    }
    None
}

fn domain_corners(net: &SurfaceNet) -> Option<[[f64; 3]; 4]> {
    let [u0, u1, v0, v1] = net.domain;
    let p00 = net.eval_with_derivs(u0, v0)?.0;
    let p10 = net.eval_with_derivs(u1, v0)?.0;
    let p01 = net.eval_with_derivs(u0, v1)?.0;
    let p11 = net.eval_with_derivs(u1, v1)?.0;
    Some([p00, p10, p01, p11])
}

fn corners_match_dihedral(
    ca: &[[f64; 3]; 4],
    cb: &[[f64; 3]; 4],
    swap_uv: bool,
    flip_u: bool,
    flip_v: bool,
    tol_3d: f64,
) -> bool {
    // Corner index encoding: 0=(0,0), 1=(1,0), 2=(0,1), 3=(1,1).
    for iu in 0..2 {
        for iv in 0..2 {
            let a_idx = iv * 2 + iu;
            let tu = if flip_u { 1 - iu } else { iu };
            let tv = if flip_v { 1 - iv } else { iv };
            let (bu, bv) = if swap_uv { (tv, tu) } else { (tu, tv) };
            let b_idx = bv * 2 + bu;
            let (Some(&pa), Some(&pb)) = (ca.get(a_idx), cb.get(b_idx)) else {
                return false;
            };
            if norm3(sub3(pa, pb)) > tol_3d {
                return false;
            }
        }
    }
    true
}

/// Stack item for adaptive proximity certification:
/// `(piece_idx_in_a, [u0, u1, v0, v1], corner_b_hints [b00, b10, b01, b11], depth)`.
type ProxWorkItem = (usize, [f64; 4], [(f64, f64); 4], usize);

type ShiftedNet = (Vec<[f64; 4]>, Vec<[f64; 3]>);

/// Directed certified enclosure of `sup_{(u, v) in D_A} dist(A(u, v), B) <= tol_3d`.
///
/// Every leaf rectangle partitions `A`'s initial Bézier pieces with zero gaps; each leaf carries
/// an explicit affine map `psi` into ONE Bézier span of `B`, certified by exact Bernstein
/// convex-hull upper bound `bezier_distance_upper_bound <= tol_3d`.
#[allow(clippy::too_many_arguments)]
fn certify_directed_proximity(
    a: &SurfaceNet,
    b: &SurfaceNet,
    seed_map: AffineMap,
    swap_uv: bool,
    flip_u: bool,
    flip_v: bool,
    tol_3d: f64,
    pad: f64,
) -> Option<f64> {
    let mut b_u_knots = collect_piece_breaks(&b.pieces, true);
    let mut b_v_knots = collect_piece_breaks(&b.pieces, false);
    b_u_knots.sort_by(f64::total_cmp);
    b_v_knots.sort_by(f64::total_cmp);

    let b_u_eps = knot_merge_eps(b.domain[0], b.domain[1]);
    let b_v_eps = knot_merge_eps(b.domain[2], b.domain[3]);

    let mut stack: Vec<ProxWorkItem> = Vec::new();
    for (idx, pa) in a.pieces.iter().enumerate() {
        let rect = [pa.u0, pa.u1, pa.v0, pa.v1];
        let hints = [
            seed_map.apply_clamped(pa.u0, pa.v0, b.domain),
            seed_map.apply_clamped(pa.u1, pa.v0, b.domain),
            seed_map.apply_clamped(pa.u0, pa.v1, b.domain),
            seed_map.apply_clamped(pa.u1, pa.v1, b.domain),
        ];
        stack.push((idx, rect, hints, 0));
    }

    let mut visited: usize = 0;
    let mut certified_max = 0.0_f64;

    while let Some((pa_idx, rect, hints, depth)) = stack.pop() {
        visited += 1;
        if visited > MAX_PROX_CELLS {
            return None;
        }
        let pa = a.pieces.get(pa_idx)?;
        let [u0, u1, v0, v1] = rect;
        if !(u0 < u1 && v0 < v1) {
            return None;
        }

        // 1. Invert all 4 corners of `rect` onto `B`; reject immediately if any corner is off by
        // more than `tol_3d`.
        let corner_uvs = [(u0, v0), (u1, v0), (u0, v1), (u1, v1)];
        let mut feet = [(0.0_f64, 0.0_f64); 4];
        for ((&(cu, cv), &hint), slot) in corner_uvs.iter().zip(&hints).zip(feet.iter_mut()) {
            let p = eval_cell_at_uv(pa, cu, cv)?;
            let foot = invert_onto_net(b, p, hint, tol_3d, pad)?;
            *slot = foot;
        }

        // 2. Extract the axis-aligned affine target rectangle on `B` along A's u and v axes.
        let coord_u = |f: (f64, f64)| if swap_uv { f.1 } else { f.0 };
        let coord_v = |f: (f64, f64)| if swap_uv { f.0 } else { f.1 };
        let (b_u_dom, b_v_dom) = if swap_uv {
            ((b.domain[2], b.domain[3]), (b.domain[0], b.domain[1]))
        } else {
            ((b.domain[0], b.domain[1]), (b.domain[2], b.domain[3]))
        };
        let bu0 = clamp_bounds(
            0.5 * (coord_u(feet[0]) + coord_u(feet[2])),
            b_u_dom.0,
            b_u_dom.1,
        );
        let bu1 = clamp_bounds(
            0.5 * (coord_u(feet[1]) + coord_u(feet[3])),
            b_u_dom.0,
            b_u_dom.1,
        );
        let bv0 = clamp_bounds(
            0.5 * (coord_v(feet[0]) + coord_v(feet[1])),
            b_v_dom.0,
            b_v_dom.1,
        );
        let bv1 = clamp_bounds(
            0.5 * (coord_v(feet[2]) + coord_v(feet[3])),
            b_v_dom.0,
            b_v_dom.1,
        );

        let sign_u_ok = if flip_u { bu0 > bu1 } else { bu1 > bu0 };
        let sign_v_ok = if flip_v { bv0 > bv1 } else { bv1 > bv0 };
        if !(sign_u_ok && sign_v_ok) {
            return None;
        }
        let (mut bu_lo, mut bu_hi) = if bu0 <= bu1 { (bu0, bu1) } else { (bu1, bu0) };
        let (mut bv_lo, mut bv_hi) = if bv0 <= bv1 { (bv0, bv1) } else { (bv1, bv0) };

        // 3. Check if the target rectangle crosses an interior knot of `B`.
        // Snap ONLY when the actual 3D displacement of snapping to `kb` is <= 0.05 * tol_3d;
        // otherwise split `A`'s cell at the exact Newton preimage of `kb` so both children align
        // cleanly with `kb` in a single split.
        let (knots_u, eps_u, knots_v, eps_v) = if swap_uv {
            (&b_v_knots, b_v_eps, &b_u_knots, b_u_eps)
        } else {
            (&b_u_knots, b_u_eps, &b_v_knots, b_v_eps)
        };
        let snap_dist_3d = 0.05 * tol_3d;
        if let Some(kb) = first_interior_break(knots_u, bu_lo, bu_hi, eps_u) {
            let bm_v = 0.5 * (bv_lo + bv_hi);
            let eval_bu = |bu_val: f64| -> Option<[f64; 3]> {
                let (s, t) = if swap_uv {
                    (bm_v, bu_val)
                } else {
                    (bu_val, bm_v)
                };
                Some(b.eval_with_derivs(s, t)?.0)
            };
            let p_kb = eval_bu(kb);
            let d_lo = p_kb
                .zip(eval_bu(bu_lo))
                .map_or(f64::INFINITY, |(x, y)| norm3(sub3(x, y)));
            let d_hi = p_kb
                .zip(eval_bu(bu_hi))
                .map_or(f64::INFINITY, |(x, y)| norm3(sub3(x, y)));
            if d_lo <= snap_dist_3d && kb < bu_hi - eps_u {
                bu_lo = kb;
            } else if d_hi <= snap_dist_3d && kb > bu_lo + eps_u {
                bu_hi = kb;
            } else {
                if depth >= MAX_PROX_DEPTH {
                    return None;
                }
                let u_cut = p_kb
                    .and_then(|p_cut| {
                        let frac0 = clamp_bounds((kb - bu0) / (bu1 - bu0), 1e-6, 1.0 - 1e-6);
                        newton_on_piece_from(
                            pa,
                            p_cut,
                            u0 + frac0 * (u1 - u0),
                            0.5 * (v0 + v1),
                            tol_3d.max(1e-6),
                        )
                    })
                    .map(|(u_found, _)| u_found)
                    .filter(|&uf| uf > u0 + 1e-11 * (u1 - u0) && uf < u1 - 1e-11 * (u1 - u0))
                    .unwrap_or_else(|| {
                        let frac = clamp_bounds((kb - bu0) / (bu1 - bu0), 0.05, 0.95);
                        u0 + frac * (u1 - u0)
                    });
                if !(u_cut > u0 && u_cut < u1) {
                    return None;
                }
                let frac = clamp_bounds((u_cut - u0) / (u1 - u0), 0.0, 1.0);
                let hb = lerp2(feet[0], feet[1], frac);
                let ht = lerp2(feet[2], feet[3], frac);
                stack.push((
                    pa_idx,
                    [u_cut, u1, v0, v1],
                    [hb, feet[1], ht, feet[3]],
                    depth + 1,
                ));
                stack.push((
                    pa_idx,
                    [u0, u_cut, v0, v1],
                    [feet[0], hb, feet[2], ht],
                    depth + 1,
                ));
                continue;
            }
        }
        // Re-check if another interior u-knot still lies inside [bu_lo, bu_hi] after snapping.
        if let Some(kb) = first_interior_break(knots_u, bu_lo, bu_hi, eps_u) {
            if depth >= MAX_PROX_DEPTH {
                return None;
            }
            let frac = clamp_bounds((kb - bu0) / (bu1 - bu0), 0.05, 0.95);
            let um = u0 + frac * (u1 - u0);
            if !(um > u0 && um < u1) {
                return None;
            }
            let hb = lerp2(feet[0], feet[1], frac);
            let ht = lerp2(feet[2], feet[3], frac);
            stack.push((
                pa_idx,
                [um, u1, v0, v1],
                [hb, feet[1], ht, feet[3]],
                depth + 1,
            ));
            stack.push((
                pa_idx,
                [u0, um, v0, v1],
                [feet[0], hb, feet[2], ht],
                depth + 1,
            ));
            continue;
        }
        if let Some(kb) = first_interior_break(knots_v, bv_lo, bv_hi, eps_v) {
            let bm_u = 0.5 * (bu_lo + bu_hi);
            let eval_bv = |bv_val: f64| -> Option<[f64; 3]> {
                let (s, t) = if swap_uv {
                    (bv_val, bm_u)
                } else {
                    (bm_u, bv_val)
                };
                Some(b.eval_with_derivs(s, t)?.0)
            };
            let p_kb = eval_bv(kb);
            let d_lo = p_kb
                .zip(eval_bv(bv_lo))
                .map_or(f64::INFINITY, |(x, y)| norm3(sub3(x, y)));
            let d_hi = p_kb
                .zip(eval_bv(bv_hi))
                .map_or(f64::INFINITY, |(x, y)| norm3(sub3(x, y)));
            if d_lo <= snap_dist_3d && kb < bv_hi - eps_v {
                bv_lo = kb;
            } else if d_hi <= snap_dist_3d && kb > bv_lo + eps_v {
                bv_hi = kb;
            } else {
                if depth >= MAX_PROX_DEPTH {
                    return None;
                }
                let v_cut = p_kb
                    .and_then(|p_cut| {
                        let frac0 = clamp_bounds((kb - bv0) / (bv1 - bv0), 1e-6, 1.0 - 1e-6);
                        newton_on_piece_from(
                            pa,
                            p_cut,
                            0.5 * (u0 + u1),
                            v0 + frac0 * (v1 - v0),
                            tol_3d.max(1e-6),
                        )
                    })
                    .map(|(_, v_found)| v_found)
                    .filter(|&vf| vf > v0 + 1e-11 * (v1 - v0) && vf < v1 - 1e-11 * (v1 - v0))
                    .unwrap_or_else(|| {
                        let frac = clamp_bounds((kb - bv0) / (bv1 - bv0), 0.05, 0.95);
                        v0 + frac * (v1 - v0)
                    });
                if !(v_cut > v0 && v_cut < v1) {
                    return None;
                }
                let frac = clamp_bounds((v_cut - v0) / (v1 - v0), 0.0, 1.0);
                let hl = lerp2(feet[0], feet[2], frac);
                let hr = lerp2(feet[1], feet[3], frac);
                stack.push((
                    pa_idx,
                    [u0, u1, v_cut, v1],
                    [hl, hr, feet[2], feet[3]],
                    depth + 1,
                ));
                stack.push((
                    pa_idx,
                    [u0, u1, v0, v_cut],
                    [feet[0], feet[1], hl, hr],
                    depth + 1,
                ));
                continue;
            }
        }
        if let Some(kb) = first_interior_break(knots_v, bv_lo, bv_hi, eps_v) {
            if depth >= MAX_PROX_DEPTH {
                return None;
            }
            let frac = clamp_bounds((kb - bv0) / (bv1 - bv0), 0.05, 0.95);
            let vm = v0 + frac * (v1 - v0);
            if !(vm > v0 && vm < v1) {
                return None;
            }
            let hl = lerp2(feet[0], feet[2], frac);
            let hr = lerp2(feet[1], feet[3], frac);
            stack.push((
                pa_idx,
                [u0, u1, vm, v1],
                [hl, hr, feet[2], feet[3]],
                depth + 1,
            ));
            stack.push((
                pa_idx,
                [u0, u1, v0, vm],
                [feet[0], feet[1], hl, hr],
                depth + 1,
            ));
            continue;
        }

        // 4. Target rectangle lies strictly inside ONE Bézier piece `pb` of `B`.
        let (sb_lo, sb_hi, tb_lo, tb_hi) = if swap_uv {
            (bv_lo, bv_hi, bu_lo, bu_hi)
        } else {
            (bu_lo, bu_hi, bv_lo, bv_hi)
        };
        let pb = find_piece_at(&b.pieces, 0.5 * (sb_lo + sb_hi), 0.5 * (tb_lo + tb_hi))?;
        if pb.u0 > sb_lo + b_u_eps
            || pb.u1 < sb_hi - b_u_eps
            || pb.v0 > tb_lo + b_v_eps
            || pb.v1 < tb_hi - b_v_eps
        {
            return None;
        }

        // Restrict source `pa` OUTWARD (superset of `[u0, u1] x [v0, v1]`) and target `pb` INWARD
        // (subset of `pb subset B`), then orient `rb` to match `ra`.
        let ra = restrict_cell_outward(pa, u0, u1, v0, v1)?;
        let sb_lo_c = clamp_bounds(sb_lo, pb.u0, pb.u1);
        let sb_hi_c = clamp_bounds(sb_hi, pb.u0, pb.u1);
        let tb_lo_c = clamp_bounds(tb_lo, pb.v0, pb.v1);
        let tb_hi_c = clamp_bounds(tb_hi, pb.v0, pb.v1);
        let rb_raw = restrict_cell_inward(pb, sb_lo_c, sb_hi_c, tb_lo_c, tb_hi_c)?;
        let rb = orient_cell(&rb_raw, swap_uv, flip_u, flip_v)?;

        // 5. Compute the exact outward-rounded Bernstein convex-hull upper bound on
        // `sup ||ra - rb||_2`.
        let bound = bezier_distance_upper_bound(&ra, &rb)?;
        if bound <= tol_3d {
            certified_max = certified_max.max(bound);
            continue;
        }

        // 6. Early reject if the cell midpoint itself is farther than `tol_3d` from `B`.
        let um = 0.5 * (u0 + u1);
        let vm = 0.5 * (v0 + v1);
        let p_mid = eval_cell_at_uv(pa, um, vm)?;
        let mid_hint = (
            0.25 * (feet[0].0 + feet[1].0 + feet[2].0 + feet[3].0),
            0.25 * (feet[0].1 + feet[1].1 + feet[2].1 + feet[3].1),
        );
        let _ = invert_onto_net(b, p_mid, mid_hint, tol_3d, pad)?;

        if depth >= MAX_PROX_DEPTH {
            return None;
        }

        // 7. Split along whichever parameter direction shows larger midpoint discrepancy between
        // `ra` and `rb` (avoids splitting along a direction whose knots already match).
        let err_u = norm3(sub3(
            eval_bez_cell(&ra, 0.5, 0.0)?.0,
            eval_bez_cell(&rb, 0.5, 0.0)?.0,
        ))
        .max(norm3(sub3(
            eval_bez_cell(&ra, 0.5, 1.0)?.0,
            eval_bez_cell(&rb, 0.5, 1.0)?.0,
        )));
        let err_v = norm3(sub3(
            eval_bez_cell(&ra, 0.0, 0.5)?.0,
            eval_bez_cell(&rb, 0.0, 0.5)?.0,
        ))
        .max(norm3(sub3(
            eval_bez_cell(&ra, 1.0, 0.5)?.0,
            eval_bez_cell(&rb, 1.0, 0.5)?.0,
        )));
        if err_u >= err_v {
            let hb = lerp2(feet[0], feet[1], 0.5);
            let ht = lerp2(feet[2], feet[3], 0.5);
            stack.push((
                pa_idx,
                [um, u1, v0, v1],
                [hb, feet[1], ht, feet[3]],
                depth + 1,
            ));
            stack.push((
                pa_idx,
                [u0, um, v0, v1],
                [feet[0], hb, feet[2], ht],
                depth + 1,
            ));
        } else {
            let hl = lerp2(feet[0], feet[2], 0.5);
            let hr = lerp2(feet[1], feet[3], 0.5);
            stack.push((
                pa_idx,
                [u0, u1, vm, v1],
                [hl, hr, feet[2], feet[3]],
                depth + 1,
            ));
            stack.push((
                pa_idx,
                [u0, u1, v0, vm],
                [feet[0], feet[1], hl, hr],
                depth + 1,
            ));
        }
    }

    Some(certified_max)
}

/// The callers accumulate strictly non-negative error bounds. Reject non-finite or
/// invalid inputs before applying the shared outward interval operations.
fn add_bound(x: f64, y: f64) -> Option<f64> {
    nonnegative_bound(x, y, Ivl::add_ulp)
}

fn div_bound(x: f64, y: f64) -> Option<f64> {
    nonnegative_bound(x, y, Ivl::div_ulp)
}

fn finite_norm3_upper(v: [f64; 3]) -> Option<f64> {
    let hi = norm3_upper(v);
    hi.is_finite().then_some(hi)
}

fn nonnegative_bound(x: f64, y: f64, op: fn(Ivl, Ivl) -> Ivl) -> Option<f64> {
    if !(x.is_finite() && y.is_finite() && x >= 0.0 && y >= 0.0) {
        return None;
    }
    let hi = op(Ivl::from(x), Ivl::from(y)).hi;
    hi.is_finite().then_some(hi)
}

/// Exact outward-rounded Bernstein convex-hull upper bound on
/// `sup_{(s, t) in [0, 1]^2} ||ra(s, t) - rb(s, t)||_2`, propagating per-coefficient input errors
/// (`err_xyz`, `err_w`) through the cross-product and using a downward-rounded positive
/// denominator bound, overflow/underflow-safe upward Euclidean norm, and upward division.
fn bezier_distance_upper_bound(ra: &BezCell, rb: &BezCell) -> Option<f64> {
    let first_a = ra.c.first()?;
    let first_b = rb.c.first()?;
    let (wa0, wb0) = (first_a[3], first_b[3]);
    let mut const_w_a = ra.err_w == 0.0;
    let mut const_w_b = rb.err_w == 0.0;
    let mut min_wa = f64::INFINITY;
    let mut min_wb = f64::INFINITY;
    for h in &ra.c {
        if !(h[0].is_finite()
            && h[1].is_finite()
            && h[2].is_finite()
            && h[3].is_finite()
            && h[3] > 0.0)
        {
            return None;
        }
        if h[3] != wa0 {
            const_w_a = false;
        }
        min_wa = min_wa.min(h[3]);
    }
    for h in &rb.c {
        if !(h[0].is_finite()
            && h[1].is_finite()
            && h[2].is_finite()
            && h[3].is_finite()
            && h[3] > 0.0)
        {
            return None;
        }
        if h[3] != wb0 {
            const_w_b = false;
        }
        min_wb = min_wb.min(h[3]);
    }

    // Fast path: exact constant positive weights (`err_w == 0`) and equal degrees.
    if const_w_a && const_w_b && ra.du == rb.du && ra.dv == rb.dv {
        let mut max_d = 0.0_f64;
        for (ha, hb) in ra.c.iter().zip(&rb.c) {
            let mut comps = [0.0_f64; 3];
            for (slot, (&av, &bv)) in comps
                .iter_mut()
                .zip(ha.iter().take(3).zip(hb.iter().take(3)))
            {
                let pa = av / wa0;
                let pb = bv / wb0;
                if !(pa.is_finite() && pb.is_finite()) {
                    return None;
                }
                // Single IEEE-754 division rounding error <= 0.5 ulp(pa) <= next_up(|pa|) - |pa|
                // (exact `0.0` when `av == 0.0` or `wa0 == 1.0`; even on underflow `av != 0, pa == 0`,
                // `next_up(0.0) - 0.0 = 2^-1074 > 0.5 * 2^-1074`).
                let div_err_a = if av == 0.0 || wa0 == 1.0 {
                    0.0
                } else {
                    next_up(pa.abs()) - pa.abs()
                };
                let div_err_b = if bv == 0.0 || wb0 == 1.0 {
                    0.0
                } else {
                    next_up(pb.abs()) - pb.abs()
                };
                let err_pa = add_bound(div_bound(ra.err_xyz, wa0)?, div_err_a)?;
                let err_pb = add_bound(div_bound(rb.err_xyz, wb0)?, div_err_b)?;
                let diff_raw = (pa - pb).abs();
                if !diff_raw.is_finite() {
                    return None;
                }
                let sub_err = if pa == pb {
                    0.0
                } else {
                    next_up(diff_raw) - diff_raw
                };
                *slot = add_bound(add_bound(diff_raw, sub_err)?, add_bound(err_pa, err_pb)?)?;
            }
            let d = finite_norm3_upper(comps)?;
            max_d = max_d.max(d);
        }
        return max_d.is_finite().then_some(max_d);
    }

    // General rational / unequal-degree path: downward-rounded positive denominator and
    // per-term propagated input error `|a| e_b + |b| e_a + e_a e_b` + local summation roundoff.
    if ra.du > MAX_PATCH_DEGREE
        || ra.dv > MAX_PATCH_DEGREE
        || rb.du > MAX_PATCH_DEGREE
        || rb.dv > MAX_PATCH_DEGREE
    {
        return None;
    }
    let min_wa_lo = next_down(min_wa - ra.err_w);
    let min_wb_lo = next_down(min_wb - rb.err_w);
    if !(min_wa_lo > 0.0 && min_wb_lo > 0.0) {
        return None;
    }
    let denom_lo = next_down(min_wa_lo * min_wb_lo);
    if !(denom_lo.is_finite() && denom_lo > 0.0) {
        return None;
    }

    let origin = [first_a[0] / wa0, first_a[1] / wa0, first_a[2] / wa0];
    if !origin.iter().all(|x| x.is_finite()) {
        return None;
    }
    let shift_net = |cell: &BezCell| -> Option<ShiftedNet> {
        let mut pts = try_vec(cell.c.len())?;
        let mut errs = try_vec(cell.c.len())?;
        for h in &cell.c {
            let w = h[3];
            let mut sh = [0.0_f64; 4];
            let mut er = [0.0_f64; 3];
            sh[3] = w;
            for (((&ok, &hk), sk), ek) in origin
                .iter()
                .zip(h.iter().take(3))
                .zip(sh.iter_mut().take(3))
                .zip(er.iter_mut())
            {
                let ow = ok * w;
                let s = hk - ow;
                let e_shift = next_up(
                    next_up(cell.err_xyz + next_up(ok.abs() * cell.err_w))
                        + next_up(4.0 * f64::EPSILON * (hk.abs() + ow.abs()) + f64::MIN_POSITIVE),
                );
                if !(s.is_finite() && e_shift.is_finite()) {
                    return None;
                }
                *sk = s;
                *ek = e_shift;
            }
            pts.push(sh);
            errs.push(er);
        }
        Some((pts, errs))
    };
    let (xa, ea) = shift_net(ra)?;
    let (xb, eb) = shift_net(rb)?;

    let du = ra.du + rb.du;
    let dv = ra.dv + rb.dv;
    let out_len = (du + 1).checked_mul(dv + 1)?;
    let ru = bern_product_ratios(ra.du, rb.du)?;
    let rv = bern_product_ratios(ra.dv, rb.dv)?;
    let mut comp = [
        vec![0.0_f64; out_len],
        vec![0.0_f64; out_len],
        vec![0.0_f64; out_len],
    ];
    let mut comp_err = [
        vec![0.0_f64; out_len],
        vec![0.0_f64; out_len],
        vec![0.0_f64; out_len],
    ];
    for i in 0..=ra.du {
        for m in 0..=rb.du {
            let fac_u = *ru.get(i * (rb.du + 1) + m)?;
            let out_i = i + m;
            for j in 0..=ra.dv {
                let idx_a = i * (ra.dv + 1) + j;
                let ha = *xa.get(idx_a)?;
                let eha = *ea.get(idx_a)?;
                for n in 0..=rb.dv {
                    let idx_b = m * (rb.dv + 1) + n;
                    let hb = *xb.get(idx_b)?;
                    let ehb = *eb.get(idx_b)?;
                    let fac_v = *rv.get(j * (rb.dv + 1) + n)?;
                    let fac = fac_u.nearest * fac_v.nearest;
                    let fac_hi = fac_u.bound.mul_ulp(fac_v.bound).hi;
                    if !fac_hi.is_finite() {
                        return None;
                    }
                    let out_idx = out_i * (dv + 1) + (j + n);
                    for (((c_vec, e_vec), (&hak, &ehak)), (&hbk, &ehbk)) in comp
                        .iter_mut()
                        .zip(comp_err.iter_mut())
                        .zip(ha.iter().take(3).zip(eha.iter()))
                        .zip(hb.iter().take(3).zip(ehb.iter()))
                    {
                        let p1 = hak * hb[3];
                        let p2 = hbk * ha[3];
                        let diff = p1 - p2;
                        let term = fac * diff;
                        // Propagate input errors `|a| e_b + |b| e_a + e_a e_b` + local roundoff.
                        let e_p1 = next_up(
                            next_up(
                                next_up(
                                    next_up(hak.abs() * rb.err_w) + next_up(hb[3].abs() * ehak),
                                ) + next_up(ehak * rb.err_w),
                            ) + next_up(2.0 * f64::EPSILON * p1.abs() + f64::MIN_POSITIVE),
                        );
                        let e_p2 = next_up(
                            next_up(
                                next_up(
                                    next_up(hbk.abs() * ra.err_w) + next_up(ha[3].abs() * ehbk),
                                ) + next_up(ehbk * ra.err_w),
                            ) + next_up(2.0 * f64::EPSILON * p2.abs() + f64::MIN_POSITIVE),
                        );
                        let e_diff = next_up(
                            next_up(e_p1 + e_p2)
                                + next_up(2.0 * f64::EPSILON * diff.abs() + f64::MIN_POSITIVE),
                        );
                        let e_term = next_up(
                            next_up(fac_hi * e_diff)
                                + next_up(6.0 * f64::EPSILON * term.abs() + f64::MIN_POSITIVE),
                        );
                        let slot = c_vec.get_mut(out_idx)?;
                        let next = *slot + term;
                        *slot = next;
                        let eslot = e_vec.get_mut(out_idx)?;
                        *eslot = next_up(
                            next_up(*eslot + e_term)
                                + next_up(2.0 * f64::EPSILON * next.abs() + f64::MIN_POSITIVE),
                        );
                    }
                }
            }
        }
    }

    let mut max_num = 0.0_f64;
    for idx in 0..out_len {
        let mut hi = [0.0_f64; 3];
        for (slot, (c_vec, e_vec)) in hi.iter_mut().zip(comp.iter().zip(comp_err.iter())) {
            let v = c_vec.get(idx).copied()?;
            let ev = e_vec.get(idx).copied()?;
            *slot = add_bound(v.abs(), ev)?;
        }
        let d = finite_norm3_upper(hi)?;
        max_num = max_num.max(d);
    }
    div_bound(max_num, denom_lo)
}

/// Reorients a Bézier cell's control net `(swap_uv, flip_u, flip_v)` with zero arithmetic.
fn orient_cell(cell: &BezCell, swap_uv: bool, flip_u: bool, flip_v: bool) -> Option<BezCell> {
    let (du, dv) = if swap_uv {
        (cell.dv, cell.du)
    } else {
        (cell.du, cell.dv)
    };
    let mut c = Vec::new();
    for i in 0..=du {
        let si = if flip_u { du - i } else { i };
        for j in 0..=dv {
            let sj = if flip_v { dv - j } else { j };
            let src = if swap_uv {
                sj * (cell.dv + 1) + si
            } else {
                si * (cell.dv + 1) + sj
            };
            c.push(*cell.c.get(src)?);
        }
    }
    Some(BezCell {
        u0: cell.u0,
        u1: cell.u1,
        v0: cell.v0,
        v1: cell.v1,
        du,
        dv,
        c,
        err_xyz: cell.err_xyz,
        err_w: cell.err_w,
    })
}

fn eval_cell_at_uv(cell: &BezCell, u: f64, v: f64) -> Option<[f64; 3]> {
    let (du, dv) = (cell.u1 - cell.u0, cell.v1 - cell.v0);
    if !(du > 0.0 && dv > 0.0) {
        return None;
    }
    let s = clamp_bounds((u - cell.u0) / du, 0.0, 1.0);
    let t = clamp_bounds((v - cell.v0) / dv, 0.0, 1.0);
    Some(eval_bez_cell(cell, s, t)?.0)
}

fn collect_piece_breaks(pieces: &[BezCell], is_u: bool) -> Vec<f64> {
    let mut out = Vec::new();
    for p in pieces {
        if is_u {
            out.push(p.u0);
            out.push(p.u1);
        } else {
            out.push(p.v0);
            out.push(p.v1);
        }
    }
    out.sort_by(f64::total_cmp);
    out.dedup();
    out
}

fn first_interior_break(knots: &[f64], lo: f64, hi: f64, eps: f64) -> Option<f64> {
    knots
        .iter()
        .copied()
        .find(|&k| k > lo + eps && k < hi - eps)
}

fn lerp2(a: (f64, f64), b: (f64, f64), t: f64) -> (f64, f64) {
    (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1))
}

/// Multi-piece Gauss-Newton foot of `p` on `net`, starting from `hint` (switching pieces if
/// Newton crosses a knot line, and falling back to any piece whose padded box contains `p`).
/// Returns `Some((u, v))` in `net.domain` ONLY when `||net(u, v) - p|| <= tol_3d`.
fn invert_onto_net(
    net: &SurfaceNet,
    p: [f64; 3],
    hint: (f64, f64),
    tol_3d: f64,
    pad: f64,
) -> Option<(f64, f64)> {
    let mut cur = (
        clamp_bounds(hint.0, net.domain[0], net.domain[1]),
        clamp_bounds(hint.1, net.domain[2], net.domain[3]),
    );
    for _ in 0..6 {
        let piece = find_piece_at(&net.pieces, cur.0, cur.1)?;
        let (du, dv) = (piece.u1 - piece.u0, piece.v1 - piece.v0);
        if !(du > 0.0 && dv > 0.0) {
            break;
        }
        let mut s = clamp_bounds((cur.0 - piece.u0) / du, 0.0, 1.0);
        let mut t = clamp_bounds((cur.1 - piece.v0) / dv, 0.0, 1.0);
        let mut diverged = false;
        for _ in 0..MAX_NEWTON_ITERS {
            let (q, ds, dt) = eval_bez_cell(piece, s, t)?;
            let res = sub3(p, q);
            let g00 = dot3(ds, ds);
            let g01 = dot3(ds, dt);
            let g11 = dot3(dt, dt);
            let damp = 1e-24 * (g00 + g11);
            let a00 = g00 + damp;
            let a11 = g11 + damp;
            let det = a00 * a11 - g01 * g01;
            if !(det.is_finite() && det > 0.0) {
                diverged = true;
                break;
            }
            let r0 = dot3(ds, res);
            let r1 = dot3(dt, res);
            let step_s = (a11 * r0 - g01 * r1) / det;
            let step_t = (-g01 * r0 + a00 * r1) / det;
            s += step_s;
            t += step_t;
            if !(s.is_finite() && t.is_finite()) || s.abs() > 3.0 || t.abs() > 3.0 {
                diverged = true;
                break;
            }
            if step_s.abs().max(step_t.abs()) < 1e-15 {
                break;
            }
        }
        if diverged {
            break;
        }
        let u_raw = piece.u0 + s * du;
        let v_raw = piece.v0 + t * dv;
        let u_clamped = clamp_bounds(u_raw, net.domain[0], net.domain[1]);
        let v_clamped = clamp_bounds(v_raw, net.domain[2], net.domain[3]);
        let in_piece = (-1e-12..=1.0 + 1e-12).contains(&s) && (-1e-12..=1.0 + 1e-12).contains(&t);
        if in_piece {
            let q = eval_cell_at_uv(piece, u_clamped, v_clamped)?;
            if norm3(sub3(q, p)) <= tol_3d {
                return Some((u_clamped, v_clamped));
            }
            break;
        }
        // Check if clamped onto domain boundary already converged.
        if (u_clamped - cur.0).abs() <= 1e-15 && (v_clamped - cur.1).abs() <= 1e-15 {
            let q = net.eval_with_derivs(u_clamped, v_clamped)?.0;
            if norm3(sub3(q, p)) <= tol_3d {
                return Some((u_clamped, v_clamped));
            }
            break;
        }
        cur = (u_clamped, v_clamped);
    }

    // Fallback: try any piece of `net` whose padded bounding box contains `p`.
    for piece in &net.pieces {
        let Some((b, _)) = cell_bounds(piece) else {
            continue;
        };
        if p[0] < b[0] - pad
            || p[0] > b[3] + pad
            || p[1] < b[1] - pad
            || p[1] > b[4] + pad
            || p[2] < b[2] - pad
            || p[2] > b[5] + pad
        {
            continue;
        }
        if let Some(uv) = newton_on_piece(piece, p, tol_3d) {
            return Some(uv);
        }
    }
    None
}

/// Exact algebraic identity check for two rational Bézier cells over the SAME `[0, 1]^2` domain:
/// certifies `X_1(s, t) W_2(s, t) - X_2(s, t) W_1(s, t) == 0` literally on every Bernstein
/// coefficient in exact `ExactRat` arithmetic (zero floating-point acceptance).
#[must_use]
pub fn exact_bezier_identical(a: &BezCell, b: &BezCell) -> bool {
    exact_bezier_identical_exact(a, b)
}

/// A Bernstein product ratio, with a nearest estimate and an outward enclosure.
#[derive(Clone, Copy)]
struct BernRatio {
    nearest: f64,
    bound: Ivl,
}

/// Bernstein product ratios with integer casts and division each enclosed.
fn bern_product_ratios(p1: usize, p2: usize) -> Option<Vec<BernRatio>> {
    let total = p1.checked_add(p2)?;
    if total > 2 * MAX_PATCH_DEGREE {
        return None;
    }
    let rows = pascal_u128(total)?;
    let r1 = rows.get(p1)?;
    let r2 = rows.get(p2)?;
    let rt = rows.get(total)?;
    let mut out = Vec::new();
    for i in 0..=p1 {
        let c1 = *r1.get(i)?;
        for m in 0..=p2 {
            let c2 = *r2.get(m)?;
            let ct = *rt.get(i + m)?;
            let num = c1.checked_mul(c2)?;
            #[allow(clippy::cast_precision_loss)]
            let to_f64 = |n: u128| {
                let f = n as f64;
                let bound = if n <= 1 << 53 {
                    Ivl::from(f)
                } else {
                    Ivl::outward_ulp(f, f)
                };
                (f, bound)
            };
            let (numerator, num_bound) = to_f64(num);
            let (denominator, den_bound) = to_f64(ct);
            out.push(BernRatio {
                nearest: numerator / denominator,
                bound: num_bound.div_ulp(den_bound),
            });
        }
    }
    Some(out)
}

/// Pascal's triangle in `u128` up to row `max_n`.
fn pascal_u128(max_n: usize) -> Option<Vec<Vec<u128>>> {
    let mut rows: Vec<Vec<u128>> = Vec::new();
    for n in 0..=max_n {
        let mut row = Vec::new();
        for k in 0..=n {
            if k == 0 || k == n {
                row.push(1);
            } else {
                let prev = rows.get(n - 1)?;
                let sum = prev.get(k - 1)?.checked_add(*prev.get(k)?)?;
                row.push(sum);
            }
        }
        rows.push(row);
    }
    Some(rows)
}

/// Vectors whose positive conical hull contains every partial derivative `dS/ds` (`dir = 0`) or
/// `dS/dt` (`dir = 1`) of a rational Bézier cell (control differences ONLY for exact constant
/// weight `h[3] == w0`; origin-shifted exact Bernstein product numerator `W H'_s - W_s H'` for
/// rational). Used by the Stage-2 normal-cone proposal filter.
fn derivative_hull_vectors(cell: &BezCell, dir: usize) -> Option<Vec<[f64; 3]>> {
    let w0 = cell.c.first()?[3];
    let rational = cell.c.iter().any(|h| h[3] != w0);
    let mut out = Vec::new();
    if !rational {
        let inv_w = 1.0 / w0;
        if dir == 0 {
            for i in 0..cell.du {
                for j in 0..=cell.dv {
                    let a = cell.c.get(i * (cell.dv + 1) + j)?;
                    let b = cell.c.get((i + 1) * (cell.dv + 1) + j)?;
                    out.push([
                        (b[0] - a[0]) * inv_w,
                        (b[1] - a[1]) * inv_w,
                        (b[2] - a[2]) * inv_w,
                    ]);
                }
            }
        } else {
            for i in 0..=cell.du {
                for j in 0..cell.dv {
                    let a = cell.c.get(i * (cell.dv + 1) + j)?;
                    let b = cell.c.get(i * (cell.dv + 1) + j + 1)?;
                    out.push([
                        (b[0] - a[0]) * inv_w,
                        (b[1] - a[1]) * inv_w,
                        (b[2] - a[2]) * inv_w,
                    ]);
                }
            }
        }
        return Some(out);
    }

    // Rational numerator `W * dH' - dW * H'` with origin shift `H' = H - O * W`.
    let first = cell.c.first()?;
    let origin = [first[0] / w0, first[1] / w0, first[2] / w0];
    let shifted: Vec<[f64; 4]> = cell
        .c
        .iter()
        .map(|h| {
            [
                h[0] - origin[0] * h[3],
                h[1] - origin[1] * h[3],
                h[2] - origin[2] * h[3],
                h[3],
            ]
        })
        .collect();
    let (n_du, n_dv) = if dir == 0 {
        (cell.du.checked_sub(1)?, cell.dv)
    } else {
        (cell.du, cell.dv.checked_sub(1)?)
    };
    let mut dh: Vec<[f64; 4]> = Vec::new();
    for i in 0..=n_du {
        for j in 0..=n_dv {
            let a = shifted.get(i * (cell.dv + 1) + j)?;
            let b = if dir == 0 {
                shifted.get((i + 1) * (cell.dv + 1) + j)?
            } else {
                shifted.get(i * (cell.dv + 1) + j + 1)?
            };
            dh.push([b[0] - a[0], b[1] - a[1], b[2] - a[2], b[3] - a[3]]);
        }
    }
    let ru = bern_product_ratios(cell.du, n_du)?;
    let rv = bern_product_ratios(cell.dv, n_dv)?;
    let out_du = cell.du + n_du;
    let out_dv = cell.dv + n_dv;
    let mut acc = vec![[0.0_f64; 3]; (out_du + 1).checked_mul(out_dv + 1)?];
    for i in 0..=cell.du {
        for m in 0..=n_du {
            let fac_u = ru.get(i * (n_du + 1) + m)?.nearest;
            for j in 0..=cell.dv {
                let h = *shifted.get(i * (cell.dv + 1) + j)?;
                for n in 0..=n_dv {
                    let d = *dh.get(m * (n_dv + 1) + n)?;
                    let fac = fac_u * rv.get(j * (n_dv + 1) + n)?.nearest;
                    let idx = (i + m) * (out_dv + 1) + (j + n);
                    if let Some(slot) = acc.get_mut(idx) {
                        slot[0] += fac * (h[3] * d[0] - d[3] * h[0]);
                        slot[1] += fac * (h[3] * d[1] - d[3] * h[1]);
                        slot[2] += fac * (h[3] * d[2] - d[3] * h[2]);
                    }
                }
            }
        }
    }
    Some(acc)
}

// ---------------------------------------------------------------------------
// Rectilinear union-boundary extraction (canceling internal joins, preserving peel lines)

/// Extracts maximal counterclockwise axis-aligned boundary segments of the union of `Identical`
/// cells in `cells[i][j]`.
#[must_use]
pub fn extract_coincident_boundary_segments(
    u_grid: &[f64],
    v_grid: &[f64],
    cells: &[Vec<CellVerdict>],
) -> Vec<GridSegment> {
    let mu = u_grid.len().saturating_sub(1);
    let nv = v_grid.len().saturating_sub(1);
    let is_id = |i: usize, j: usize| {
        cells
            .get(i)
            .and_then(|r| r.get(j))
            .is_some_and(|&v| v == CellVerdict::Identical)
    };
    let mut segs = Vec::new();

    // Bottom horizontal edges along v = v_grid[j], directed +u: cell (i, j) is Identical and
    // cell (i, j - 1) is NOT Identical (or j == 0).
    for j in 0..nv {
        let Some(&vj) = v_grid.get(j) else { continue };
        let mut i = 0;
        while i < mu {
            let keep = is_id(i, j) && (j == 0 || !is_id(i, j - 1));
            if !keep {
                i += 1;
                continue;
            }
            let start_i = i;
            while i < mu && is_id(i, j) && (j == 0 || !is_id(i, j - 1)) {
                i += 1;
            }
            if let (Some(&u_s), Some(&u_e)) = (u_grid.get(start_i), u_grid.get(i)) {
                segs.push(GridSegment {
                    start: (u_s, vj),
                    end: (u_e, vj),
                });
            }
        }
    }

    // Right vertical edges along u = u_grid[i + 1], directed +v: cell (i, j) is Identical and
    // cell (i + 1, j) is NOT Identical (or i + 1 == mu).
    for i in 0..mu {
        let Some(&ui1) = u_grid.get(i + 1) else {
            continue;
        };
        let mut j = 0;
        while j < nv {
            let keep = is_id(i, j) && (i + 1 == mu || !is_id(i + 1, j));
            if !keep {
                j += 1;
                continue;
            }
            let start_j = j;
            while j < nv && is_id(i, j) && (i + 1 == mu || !is_id(i + 1, j)) {
                j += 1;
            }
            if let (Some(&v_s), Some(&v_e)) = (v_grid.get(start_j), v_grid.get(j)) {
                segs.push(GridSegment {
                    start: (ui1, v_s),
                    end: (ui1, v_e),
                });
            }
        }
    }

    // Top horizontal edges along v = v_grid[j + 1], directed -u: cell (i, j) is Identical and
    // cell (i, j + 1) is NOT Identical (or j + 1 == nv).
    for j in 0..nv {
        let Some(&vj1) = v_grid.get(j + 1) else {
            continue;
        };
        let mut i = 0;
        while i < mu {
            let keep = is_id(i, j) && (j + 1 == nv || !is_id(i, j + 1));
            if !keep {
                i += 1;
                continue;
            }
            let start_i = i;
            while i < mu && is_id(i, j) && (j + 1 == nv || !is_id(i, j + 1)) {
                i += 1;
            }
            if let (Some(&u_s), Some(&u_e)) = (u_grid.get(start_i), u_grid.get(i)) {
                segs.push(GridSegment {
                    start: (u_e, vj1),
                    end: (u_s, vj1),
                });
            }
        }
    }

    // Left vertical edges along u = u_grid[i], directed -v: cell (i, j) is Identical and
    // cell (i - 1, j) is NOT Identical (or i == 0).
    for i in 0..mu {
        let Some(&ui) = u_grid.get(i) else { continue };
        let mut j = 0;
        while j < nv {
            let keep = is_id(i, j) && (i == 0 || !is_id(i - 1, j));
            if !keep {
                j += 1;
                continue;
            }
            let start_j = j;
            while j < nv && is_id(i, j) && (i == 0 || !is_id(i - 1, j)) {
                j += 1;
            }
            if let (Some(&v_s), Some(&v_e)) = (v_grid.get(start_j), v_grid.get(j)) {
                segs.push(GridSegment {
                    start: (ui, v_e),
                    end: (ui, v_s),
                });
            }
        }
    }

    segs
}

// ---------------------------------------------------------------------------
// Stage 2: Propose affine sub-patch maps via local Gauss-Newton & Jacobian factorization

/// Proposes candidate axis-aligned affine sub-patch maps `A -> B` using deterministic probe
/// points, bounding-box + normal-cone filtering, local Gauss-Newton, and 2x2 Jacobian
/// factorization. Every proposed map MUST pass exact Bernstein certification in `certify_with_map`.
fn propose_subpatch_maps(
    a: &SurfaceNet,
    b: &SurfaceNet,
    mag: f64,
    pad: f64,
    [box_a, box_b]: [Option<&[[f64; 6]]>; 2],
) -> Vec<AffineMap> {
    let mut out = Vec::new();
    let probes = [
        (0.5, 0.5),
        (0.25, 0.25),
        (0.75, 0.25),
        (0.25, 0.75),
        (0.75, 0.75),
        (0.05, 0.5),
        (0.95, 0.5),
        (0.5, 0.05),
        (0.5, 0.95),
    ];
    let pt_tol = 1e-8 * mag.max(1.0);

    // Direction 1: probe points of B inverted onto A (handles B subset of A and overlaps).
    for &(fs, ft) in &probes {
        if out.len() >= MAX_STAGE2_CANDIDATES {
            break;
        }
        let s_star = b.domain[0] + fs * (b.domain[1] - b.domain[0]);
        let t_star = b.domain[2] + ft * (b.domain[3] - b.domain[2]);
        let Some((p, bs, bt)) = b.eval_with_derivs(s_star, t_star) else {
            continue;
        };
        let nb = cross3(bs, bt);
        let nb_len = norm3(nb);
        let max_d = norm3(bs).max(norm3(bt));
        if !nb_len.is_finite() || nb_len <= 1e-12 * max_d * max_d {
            continue;
        }
        let nb_unit = scale3(nb, 1.0 / nb_len);
        for (i, pa) in a.pieces.iter().enumerate() {
            if out.len() >= MAX_STAGE2_CANDIDATES {
                break;
            }
            if !point_in_piece_box_and_normal(pa, box_a.and_then(|v| v.get(i)), p, nb_unit, pad) {
                continue;
            }
            let Some((u_star, v_star)) = newton_on_piece(pa, p, pt_tol) else {
                continue;
            };
            let Some((_, au_vec, av_vec)) = a.eval_with_derivs(u_star, v_star) else {
                continue;
            };
            if let Some(m) = map_from_jacobians(
                (u_star, v_star),
                (s_star, t_star),
                (au_vec, av_vec),
                (bs, bt),
            ) {
                let refined = refine_and_snap_map(a, b, m, pt_tol);
                push_unique_map(&mut out, refined);
            }
        }
    }

    // Direction 2: probe points of A inverted onto B (handles A subset of B).
    for &(fu, fv) in &probes {
        if out.len() >= MAX_STAGE2_CANDIDATES {
            break;
        }
        let u_star = a.domain[0] + fu * (a.domain[1] - a.domain[0]);
        let v_star = a.domain[2] + fv * (a.domain[3] - a.domain[2]);
        let Some((p, au_vec, av_vec)) = a.eval_with_derivs(u_star, v_star) else {
            continue;
        };
        let na = cross3(au_vec, av_vec);
        let na_len = norm3(na);
        let max_d = norm3(au_vec).max(norm3(av_vec));
        if !na_len.is_finite() || na_len <= 1e-12 * max_d * max_d {
            continue;
        }
        let na_unit = scale3(na, 1.0 / na_len);
        for (i, pb) in b.pieces.iter().enumerate() {
            if out.len() >= MAX_STAGE2_CANDIDATES {
                break;
            }
            if !point_in_piece_box_and_normal(pb, box_b.and_then(|v| v.get(i)), p, na_unit, pad) {
                continue;
            }
            let Some((s_star, t_star)) = newton_on_piece(pb, p, pt_tol) else {
                continue;
            };
            let Some((_, bs, bt)) = b.eval_with_derivs(s_star, t_star) else {
                continue;
            };
            if let Some(m) = map_from_jacobians(
                (u_star, v_star),
                (s_star, t_star),
                (au_vec, av_vec),
                (bs, bt),
            ) {
                let refined = refine_and_snap_map(a, b, m, pt_tol);
                push_unique_map(&mut out, refined);
            }
        }
    }

    out
}

/// Solves `J_B M = J_A` for the 2x2 parameter Jacobian `M` and extracts an axis-aligned
/// `AffineMap` when `M` is diagonal (`swap_uv = false`) or anti-diagonal (`swap_uv = true`).
fn map_from_jacobians(
    (u_star, v_star): (f64, f64),
    (s_star, t_star): (f64, f64),
    (au_vec, av_vec): ([f64; 3], [f64; 3]),
    (bs, bt): ([f64; 3], [f64; 3]),
) -> Option<AffineMap> {
    let g00 = dot3(bs, bs);
    let g01 = dot3(bs, bt);
    let g11 = dot3(bt, bt);
    let det = g00 * g11 - g01 * g01;
    if !(det.is_finite() && det > 1e-24 * g00 * g11) {
        return None;
    }
    let inv_det = 1.0 / det;
    let solve_col = |rhs: [f64; 3]| -> (f64, f64) {
        let r0 = dot3(bs, rhs);
        let r1 = dot3(bt, rhs);
        (
            (g11 * r0 - g01 * r1) * inv_det,
            (-g01 * r0 + g00 * r1) * inv_det,
        )
    };
    // Column 0 of M = d(s, t)/du; Column 1 of M = d(s, t)/dv.
    let (m00, m10) = solve_col(au_vec);
    let (m01, m11) = solve_col(av_vec);

    // Check tangent-plane agreement: J_B M must reproduce J_A closely.
    let err0 = sub3(add3(scale3(bs, m00), scale3(bt, m10)), au_vec);
    let err1 = sub3(add3(scale3(bs, m01), scale3(bt, m11)), av_vec);
    let norm_a = (dot3(au_vec, au_vec) + dot3(av_vec, av_vec)).sqrt();
    let norm_err = (dot3(err0, err0) + dot3(err1, err1)).sqrt();
    if !(norm_a > 0.0 && norm_err <= 1e-5 * norm_a) {
        return None;
    }

    let diag = m00.abs() + m11.abs();
    let anti = m01.abs() + m10.abs();
    if anti <= 1e-4 * diag && m00.abs() > 1e-12 && m11.abs() > 1e-12 {
        let au = m00;
        let av = m11;
        let bu = s_star - au * u_star;
        let bv = t_star - av * v_star;
        return Some(AffineMap {
            swap_uv: false,
            au,
            bu,
            av,
            bv,
        });
    }
    if diag <= 1e-4 * anti && m01.abs() > 1e-12 && m10.abs() > 1e-12 {
        let av = m01;
        let au = m10;
        let bv = s_star - av * v_star;
        let bu = t_star - au * u_star;
        return Some(AffineMap {
            swap_uv: true,
            au,
            bu,
            av,
            bv,
        });
    }
    None
}

/// Refines a Jacobian-proposed affine map by snapping mapped domain endpoints to exact knots of
/// `A` or `B` when they agree within `1e-10` of the domain width (eliminating 1e-13 drift from
/// Jacobian estimation before exact Bernstein certification).
fn refine_and_snap_map(
    a: &SurfaceNet,
    b: &SurfaceNet,
    mut map: AffineMap,
    pt_tol: f64,
) -> AffineMap {
    // First refine slopes/offsets via two interior points on the overlap if possible.
    if let Some(rect_b) = map.pullback_rect(b.domain) {
        let u0 = a.domain[0].max(rect_b[0]);
        let u1 = a.domain[1].min(rect_b[1]);
        let v0 = a.domain[2].max(rect_b[2]);
        let v1 = a.domain[3].min(rect_b[3]);
        if u1 > u0 && v1 > v0 {
            let vm = 0.5 * (v0 + v1);
            let um = 0.5 * (u0 + u1);
            let u_l = u0 + 0.25 * (u1 - u0);
            let u_r = u0 + 0.75 * (u1 - u0);
            let v_b = v0 + 0.25 * (v1 - v0);
            let v_t = v0 + 0.75 * (v1 - v0);
            let orig = map;
            let invert_a_at_b = |u_guess: f64, v_guess: f64| -> Option<(f64, f64)> {
                let (sb, tb) = orig.apply_clamped(u_guess, v_guess, b.domain);
                let (p, _, _) = b.eval_with_derivs(sb, tb)?;
                let pa = find_piece_at(&a.pieces, u_guess, v_guess)?;
                newton_on_piece_from(pa, p, u_guess, v_guess, pt_tol)
            };
            if let (Some((ul_a, _)), Some((ur_a, _))) =
                (invert_a_at_b(u_l, vm), invert_a_at_b(u_r, vm))
            {
                let du_a = ur_a - ul_a;
                if du_a.abs() > 1e-12 * (u1 - u0) {
                    let (sl, tl) = orig.apply(u_l, vm);
                    let (sr, tr) = orig.apply(u_r, vm);
                    let (bl, br) = if orig.swap_uv { (tl, tr) } else { (sl, sr) };
                    let au = (br - bl) / du_a;
                    let bu = bl - au * ul_a;
                    if au.is_finite() && bu.is_finite() && au != 0.0 {
                        map.au = au;
                        map.bu = bu;
                    }
                }
            }
            if let (Some((_, vb_a)), Some((_, vt_a))) =
                (invert_a_at_b(um, v_b), invert_a_at_b(um, v_t))
            {
                let dv_a = vt_a - vb_a;
                if dv_a.abs() > 1e-12 * (v1 - v0) {
                    let (sb, tb) = orig.apply(um, v_b);
                    let (st, tt) = orig.apply(um, v_t);
                    let (bb, bt) = if orig.swap_uv { (sb, st) } else { (tb, tt) };
                    let av = (bt - bb) / dv_a;
                    let bv = bb - av * vb_a;
                    if av.is_finite() && bv.is_finite() && av != 0.0 {
                        map.av = av;
                        map.bv = bv;
                    }
                }
            }
        }
    }

    // Snap pulled-back B domain endpoints onto exact knots of A when within 1e-10 relative.
    let snap_axis = |b_lo: f64,
                     b_hi: f64,
                     a_knots: &[f64],
                     a_span: f64,
                     slope: f64,
                     offset: f64|
     -> (f64, f64) {
        let p0 = (b_lo - offset) / slope;
        let p1 = (b_hi - offset) / slope;
        let tol = 1e-10 * a_span.max(1.0);
        let q0 = snap_to_knot(p0, a_knots, tol);
        let q1 = snap_to_knot(p1, a_knots, tol);
        if (q0 != p0 || q1 != p1) && (q1 - q0).abs() > 1e-12 * a_span {
            let new_slope = (b_hi - b_lo) / (q1 - q0);
            let new_offset = b_lo - new_slope * q0;
            if new_slope.is_finite() && new_offset.is_finite() && new_slope != 0.0 {
                return (new_slope, new_offset);
            }
        }
        (slope, offset)
    };
    let (bu_range, bv_range) = if map.swap_uv {
        ((b.domain[2], b.domain[3]), (b.domain[0], b.domain[1]))
    } else {
        ((b.domain[0], b.domain[1]), (b.domain[2], b.domain[3]))
    };
    let (au, bu) = snap_axis(
        bu_range.0,
        bu_range.1,
        &a.u_knots,
        a.domain[1] - a.domain[0],
        map.au,
        map.bu,
    );
    let (av, bv) = snap_axis(
        bv_range.0,
        bv_range.1,
        &a.v_knots,
        a.domain[3] - a.domain[2],
        map.av,
        map.bv,
    );
    AffineMap {
        swap_uv: map.swap_uv,
        au,
        bu,
        av,
        bv,
    }
}

fn snap_to_knot(x: f64, knots: &[f64], tol: f64) -> f64 {
    let mut best = x;
    let mut best_d = tol;
    for &k in knots {
        let d = (x - k).abs();
        if d < best_d {
            best_d = d;
            best = k;
        }
    }
    best
}

fn push_unique_map(list: &mut Vec<AffineMap>, cand: AffineMap) {
    let dup = list.iter().any(|m| {
        m.swap_uv == cand.swap_uv
            && (m.au - cand.au).abs() <= 1e-10 * m.au.abs().max(1.0)
            && (m.bu - cand.bu).abs() <= 1e-10 * m.bu.abs().max(1.0)
            && (m.av - cand.av).abs() <= 1e-10 * m.av.abs().max(1.0)
            && (m.bv - cand.bv).abs() <= 1e-10 * m.bv.abs().max(1.0)
    });
    if !dup {
        list.push(cand);
    }
}

/// Checks whether `p` lies inside `piece`'s padded bounding box AND `±n_unit` is compatible with
/// `piece`'s control-net normal cone (fast filter before running local Gauss-Newton).
fn point_in_piece_box_and_normal(
    piece: &BezCell,
    cached_box: Option<&[f64; 6]>,
    p: [f64; 3],
    n_unit: [f64; 3],
    pad: f64,
) -> bool {
    let Some(b) = cached_box
        .copied()
        .or_else(|| cell_bounds(piece).map(|(b, _)| b))
    else {
        return false;
    };
    if p[0] < b[0] - pad
        || p[0] > b[3] + pad
        || p[1] < b[1] - pad
        || p[1] > b[4] + pad
        || p[2] < b[2] - pad
        || p[2] > b[5] + pad
    {
        return false;
    }
    let (Some(gu), Some(gv)) = (
        derivative_hull_vectors(piece, 0),
        derivative_hull_vectors(piece, 1),
    ) else {
        return true;
    };
    // Build normal cone of cross products `a x b`; if all cross products lie in an open cone
    // `(axis, min_cos)`, require `|dot(n_unit, axis)| >= min_cos - 1e-5`.
    let mut longest = 0.0_f64;
    let mut normals = Vec::new();
    for &u in &gu {
        for &v in &gv {
            let c = cross3(u, v);
            let l = norm3(c);
            if l > longest {
                longest = l;
            }
            normals.push((c, l));
        }
    }
    let tiny = 1e-12 * longest;
    let mut sum = [0.0_f64; 3];
    let mut units = Vec::new();
    for (c, l) in normals {
        if l > tiny {
            let u = scale3(c, 1.0 / l);
            sum = add3(sum, u);
            units.push(u);
        }
    }
    let sl = norm3(sum);
    if units.is_empty() || !sl.is_finite() || sl <= 1e-12 * (units.len() as f64) {
        return true;
    }
    let axis = scale3(sum, 1.0 / sl);
    let min_cos = units.iter().fold(1.0_f64, |m, &u| m.min(dot3(u, axis)));
    if !min_cos.is_finite() || min_cos <= 1e-9 {
        return true;
    }
    dot3(n_unit, axis).abs() >= min_cos - 1e-5
}

/// Local Gauss-Newton inversion of `p` onto `piece` starting from local `(0.5, 0.5)`.
fn newton_on_piece(piece: &BezCell, p: [f64; 3], pt_tol: f64) -> Option<(f64, f64)> {
    let u0 = 0.5 * (piece.u0 + piece.u1);
    let v0 = 0.5 * (piece.v0 + piece.v1);
    newton_on_piece_from(piece, p, u0, v0, pt_tol)
}

/// Local Gauss-Newton inversion of `p` onto `piece` starting from `(u_init, v_init)`.
fn newton_on_piece_from(
    piece: &BezCell,
    p: [f64; 3],
    u_init: f64,
    v_init: f64,
    pt_tol: f64,
) -> Option<(f64, f64)> {
    let (du, dv) = (piece.u1 - piece.u0, piece.v1 - piece.v0);
    if !(du > 0.0 && dv > 0.0) {
        return None;
    }
    let mut s = clamp_bounds((u_init - piece.u0) / du, 0.0, 1.0);
    let mut t = clamp_bounds((v_init - piece.v0) / dv, 0.0, 1.0);
    for _ in 0..MAX_NEWTON_ITERS {
        let (q, ds, dt) = eval_bez_cell(piece, s, t)?;
        let res = sub3(p, q);
        let g00 = dot3(ds, ds);
        let g01 = dot3(ds, dt);
        let g11 = dot3(dt, dt);
        let damp = 1e-24 * (g00 + g11);
        let a00 = g00 + damp;
        let a11 = g11 + damp;
        let det = a00 * a11 - g01 * g01;
        if !(det.is_finite() && det > 0.0) {
            return None;
        }
        let r0 = dot3(ds, res);
        let r1 = dot3(dt, res);
        let step_s = (a11 * r0 - g01 * r1) / det;
        let step_t = (-g01 * r0 + a00 * r1) / det;
        s += step_s;
        t += step_t;
        if !(s.is_finite()
            && t.is_finite()
            && (-0.05..=1.05).contains(&s)
            && (-0.05..=1.05).contains(&t))
        {
            return None;
        }
        if step_s.abs().max(step_t.abs()) < 1e-15 {
            break;
        }
    }
    if !(-1e-9..=1.0 + 1e-9).contains(&s) || !(-1e-9..=1.0 + 1e-9).contains(&t) {
        return None;
    }
    let s = clamp_bounds(s, 0.0, 1.0);
    let t = clamp_bounds(t, 0.0, 1.0);
    let (q, _, _) = eval_bez_cell(piece, s, t)?;
    if norm3(sub3(q, p)) <= pt_tol {
        Some((piece.u0 + s * du, piece.v0 + t * dv))
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Bézier evaluation, de Casteljau restriction, and Boehm decomposition helpers

/// Evaluates `(point, dS/ds, dS/dt)` of a rational Bézier cell at local `(s, t) in [0, 1]^2`.
fn eval_bez_cell(cell: &BezCell, s: f64, t: f64) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
    let (bu, dbu) = bernstein_and_deriv(cell.du, s)?;
    let (bv, dbv) = bernstein_and_deriv(cell.dv, t)?;
    let mut h = [0.0_f64; 4];
    let mut hs = [0.0_f64; 4];
    let mut ht = [0.0_f64; 4];
    for i in 0..=cell.du {
        let bi = *bu.get(i)?;
        let dbi = *dbu.get(i)?;
        for j in 0..=cell.dv {
            let bj = *bv.get(j)?;
            let dbj = *dbv.get(j)?;
            let c = *cell.c.get(i * (cell.dv + 1) + j)?;
            let w0 = bi * bj;
            let ws = dbi * bj;
            let wt = bi * dbj;
            for ((hc, (hsc, htc)), &cc) in
                h.iter_mut().zip(hs.iter_mut().zip(ht.iter_mut())).zip(&c)
            {
                *hc += w0 * cc;
                *hsc += ws * cc;
                *htc += wt * cc;
            }
        }
    }
    if !(h[3].is_finite() && h[3] > 0.0) {
        return None;
    }
    let inv_w = 1.0 / h[3];
    let p = [h[0] * inv_w, h[1] * inv_w, h[2] * inv_w];
    let ds = [
        (hs[0] - p[0] * hs[3]) * inv_w,
        (hs[1] - p[1] * hs[3]) * inv_w,
        (hs[2] - p[2] * hs[3]) * inv_w,
    ];
    let dt = [
        (ht[0] - p[0] * ht[3]) * inv_w,
        (ht[1] - p[1] * ht[3]) * inv_w,
        (ht[2] - p[2] * ht[3]) * inv_w,
    ];
    Some((p, ds, dt))
}

/// Bernstein basis values and derivatives of degree `n` at `t`.
fn bernstein_and_deriv(n: usize, t: f64) -> Option<(Vec<f64>, Vec<f64>)> {
    let mut b = vec![0.0_f64; n + 1];
    let mut db = vec![0.0_f64; n + 1];
    *b.first_mut()? = 1.0;
    let s = 1.0 - t;
    for k in 1..=n {
        if k == n {
            let mut left = 0.0;
            for (i, d) in db.iter_mut().enumerate() {
                let right = if i < n {
                    b.get(i).copied().unwrap_or(0.0)
                } else {
                    0.0
                };
                #[allow(clippy::cast_precision_loss)]
                {
                    *d = (n as f64) * (left - right);
                }
                left = right;
            }
        }
        let mut saved = 0.0;
        for o in b.iter_mut().take(k) {
            let temp = *o;
            *o = saved + s * temp;
            saved = t * temp;
        }
        *b.get_mut(k)? = saved;
    }
    Some((b, db))
}

/// Exact-endpoint de Casteljau restriction of a homogeneous Bézier cell on `[u0, u1] x [v0, v1]`
/// to sub-rectangle `[cu0, cu1] x [cv0, cv1]` (no `1e-13` snapping).
pub fn restrict_cell(cell: &BezCell, cu0: f64, cu1: f64, cv0: f64, cv1: f64) -> Option<BezCell> {
    restrict_cell_mode(cell, cu0, cu1, cv0, cv1, 0)
}

/// Outward de Casteljau restriction for a Tier-2 source cell: rounds low endpoints downward and
/// high endpoints upward so the returned cell covers a superset of `[cu0, cu1] x [cv0, cv1]`.
fn restrict_cell_outward(
    cell: &BezCell,
    cu0: f64,
    cu1: f64,
    cv0: f64,
    cv1: f64,
) -> Option<BezCell> {
    restrict_cell_mode(cell, cu0, cu1, cv0, cv1, 1)
}

/// Inward de Casteljau restriction for a Tier-2 target cell: rounds low endpoints upward and high
/// endpoints downward so the returned cell lies strictly inside `cell`.
fn restrict_cell_inward(cell: &BezCell, cu0: f64, cu1: f64, cv0: f64, cv1: f64) -> Option<BezCell> {
    restrict_cell_mode(cell, cu0, cu1, cv0, cv1, -1)
}

/// Mode: `0` = nearest, `+1` = outward (superset), `-1` = inward (subset). Zero `1e-13` snapping.
fn restrict_cell_mode(
    cell: &BezCell,
    cu0: f64,
    cu1: f64,
    cv0: f64,
    cv1: f64,
    mode: i8,
) -> Option<BezCell> {
    let (du_span, dv_span) = (cell.u1 - cell.u0, cell.v1 - cell.v0);
    if !(du_span > 0.0 && dv_span > 0.0 && cu0 < cu1 && cv0 < cv1) {
        return None;
    }
    let map_lo = |c: f64, a: f64, span: f64| -> f64 {
        if c <= a {
            return 0.0;
        }
        let raw = (c - a) / span;
        let adj = match mode.cmp(&0) {
            std::cmp::Ordering::Greater => next_down(next_down(c - a) / next_up(span)),
            std::cmp::Ordering::Less => next_up(next_up(c - a) / next_down(span)),
            std::cmp::Ordering::Equal => raw,
        };
        clamp_bounds(adj, 0.0, 1.0)
    };
    let map_hi = |c: f64, a: f64, b: f64, span: f64| -> f64 {
        if c >= b {
            return 1.0;
        }
        let raw = (c - a) / span;
        let adj = match mode.cmp(&0) {
            std::cmp::Ordering::Greater => next_up(next_up(c - a) / next_down(span)),
            std::cmp::Ordering::Less => next_down(next_down(c - a) / next_up(span)),
            std::cmp::Ordering::Equal => raw,
        };
        clamp_bounds(adj, 0.0, 1.0)
    };
    let s0 = map_lo(cu0, cell.u0, du_span);
    let s1 = map_hi(cu1, cell.u0, cell.u1, du_span);
    let t0 = map_lo(cv0, cell.v0, dv_span);
    let t1 = map_hi(cv1, cell.v0, cell.v1, dv_span);
    if !(s0 < s1 && t0 < t1) {
        return None;
    }
    // An actual subinterval can round to the entire normalized axis. Do not
    // relabel the original control net with new endpoints and zero error.
    if (s0 == 0.0 && s1 == 1.0 && (cu0 != cell.u0 || cu1 != cell.u1))
        || (t0 == 0.0 && t1 == 1.0 && (cv0 != cell.v0 || cv1 != cell.v1))
    {
        return None;
    }
    let mut out = cell.clone();
    if s0 > 0.0 || s1 < 1.0 {
        out = restrict_cell_dir(&out, 0, s0, s1)?;
    }
    if t0 > 0.0 || t1 < 1.0 {
        out = restrict_cell_dir(&out, 1, t0, t1)?;
    }
    out.u0 = cu0;
    out.u1 = cu1;
    out.v0 = cv0;
    out.v1 = cv1;
    Some(out)
}

/// Restricts a homogeneous Bézier cell along `dir` (`0` = u, `1` = v) to `[lo, hi] subset [0, 1]`
/// using well-conditioned convex de Casteljau splits.
fn restrict_cell_dir(cell: &BezCell, dir: usize, lo: f64, hi: f64) -> Option<BezCell> {
    if lo <= 0.0 && hi >= 1.0 {
        return Some(cell.clone());
    }
    if lo >= 0.5 {
        let right = split_cell_dir(cell, dir, lo)?.1;
        if hi >= 1.0 {
            return Some(right);
        }
        let x = clamp_bounds((hi - lo) / (1.0 - lo), 0.0, 1.0);
        Some(split_cell_dir(&right, dir, x)?.0)
    } else {
        let left = if hi < 1.0 {
            split_cell_dir(cell, dir, hi)?.0
        } else {
            cell.clone()
        };
        if lo <= 0.0 {
            return Some(left);
        }
        let x = clamp_bounds(lo / hi, 0.0, 1.0);
        Some(split_cell_dir(&left, dir, x)?.1)
    }
}

/// Splits a homogeneous Bézier cell along `dir` (`0` = u, `1` = v) at `x in [0, 1]`,
/// propagating outward per-coordinate and weight rounding error bounds.
fn split_cell_dir(cell: &BezCell, dir: usize, x: f64) -> Option<(BezCell, BezCell)> {
    let (du, dv) = (cell.du, cell.dv);
    let (n, m) = if dir == 0 { (du, dv) } else { (dv, du) };
    let idx = |i: usize, j: usize| -> usize {
        if dir == 0 {
            i * (dv + 1) + j
        } else {
            j * (dv + 1) + i
        }
    };
    let unit_w = cell.err_w == 0.0 && cell.c.iter().all(|h| h[3] == 1.0);
    let mut left = vec![[0.0_f64; 4]; cell.c.len()];
    let mut right = vec![[0.0_f64; 4]; cell.c.len()];
    let mut work = vec![[0.0_f64; 4]; n + 1];
    let ox = 1.0 - x;
    let mut max_xyz = 0.0_f64;
    let mut max_w = 0.0_f64;
    for h in &cell.c {
        max_xyz = max_xyz.max(h[0].abs()).max(h[1].abs()).max(h[2].abs());
        max_w = max_w.max(h[3].abs());
    }
    let mut err_xyz = cell.err_xyz;
    let mut err_w = cell.err_w;
    for _ in 0..n {
        err_xyz = next_up(err_xyz + next_up(8.0 * f64::EPSILON * max_xyz + f64::MIN_POSITIVE));
        if !unit_w {
            err_w = next_up(err_w + next_up(8.0 * f64::EPSILON * max_w + f64::MIN_POSITIVE));
        }
    }
    for j in 0..=m {
        for i in 0..=n {
            *work.get_mut(i)? = *cell.c.get(idx(i, j))?;
        }
        for r in 0..=n {
            *left.get_mut(idx(r, j))? = *work.first()?;
            *right.get_mut(idx(n - r, j))? = *work.get(n - r)?;
            for i in 0..(n - r) {
                let a = *work.get(i)?;
                let b = *work.get(i + 1)?;
                let slot = work.get_mut(i)?;
                for ((s, &av), &bv) in slot
                    .iter_mut()
                    .take(3)
                    .zip(a.iter().take(3))
                    .zip(b.iter().take(3))
                {
                    *s = ox * av + x * bv;
                }
                slot[3] = if unit_w { 1.0 } else { ox * a[3] + x * b[3] };
            }
        }
    }
    Some((
        BezCell {
            u0: cell.u0,
            u1: cell.u1,
            v0: cell.v0,
            v1: cell.v1,
            du,
            dv,
            c: left,
            err_xyz,
            err_w,
        },
        BezCell {
            u0: cell.u0,
            u1: cell.u1,
            v0: cell.v0,
            v1: cell.v1,
            du,
            dv,
            c: right,
            err_xyz,
            err_w,
        },
    ))
}

struct CurveSpan {
    t0: f64,
    t1: f64,
    points: Vec<[f64; 4]>,
    err_xyz: f64,
    err_w: f64,
}

/// Span index of `t` in `knots` at degree `p` with `n + 1` control points.
fn span_of(knots: &[f64], p: usize, n: usize, t: f64) -> Option<usize> {
    if t >= *knots.get(n + 1)? {
        let mut k = n;
        while k > p && *knots.get(k)? >= *knots.get(k + 1)? {
            k -= 1;
        }
        return Some(k);
    }
    let mut k = p;
    while k < n && *knots.get(k + 1)? <= t {
        k += 1;
    }
    Some(k)
}

/// Knot insertion is a fixed linear operator on homogeneous poles for a given axis.
/// Its indices and blend fractions depend only on knots, not on the transverse row
/// or its weights. Prepare once per axis; propagate each row's own errors as before.
struct AxisExtraction {
    input_count: usize,
    insertions: Vec<(usize, Vec<f64>)>,
    spans: Vec<(usize, usize, f64, f64)>,
}

impl AxisExtraction {
    fn new(knots_in: &[f64], p: usize, input_count: usize) -> Option<Self> {
        let mut knots = knots_in.to_vec();
        let mut count = input_count;
        let start = *knots.get(p)?;
        let end = *knots.get(count)?;
        if !(start.is_finite() && end.is_finite()) || start >= end {
            return None;
        }
        let mut values: Vec<_> = knots
            .iter()
            .copied()
            .filter(|&t| t >= start && t <= end)
            .collect();
        values.sort_by(f64::total_cmp);
        values.dedup();
        let mut insertions = Vec::new();
        for t in values {
            let mult = knots.iter().filter(|&&k| k == t).count();
            for _ in mult..p {
                let k = span_of(&knots, p, count.checked_sub(1)?, t)?;
                let lo = k.checked_sub(p)?;
                let mut alpha = try_vec(p)?;
                for i in lo.checked_add(1)?..=k {
                    let ki = *knots.get(i)?;
                    let denom = *knots.get(i.checked_add(p)?)? - ki;
                    if !denom.is_finite() || denom <= 0.0 {
                        return None;
                    }
                    alpha.push((t - ki) / denom);
                }
                insertions.push((lo, alpha));
                let at = k.checked_add(1)?;
                if at > knots.len() {
                    return None;
                }
                knots.try_reserve(1).ok()?;
                knots.insert(at, t);
                count = count.checked_add(1)?;
            }
        }
        let mut spans = Vec::new();
        for (k, pair) in knots.windows(2).enumerate().take(count).skip(p) {
            if let &[t0, t1] = pair {
                if t0 < t1 && t0 >= start && t1 <= end {
                    spans.push((k.checked_sub(p)?, k.checked_add(1)?, t0, t1));
                }
            }
        }
        Some(Self {
            input_count,
            insertions,
            spans,
        })
    }

    fn apply(
        &self,
        input: Vec<[f64; 4]>,
        init_xyz: f64,
        init_w: f64,
        unit: bool,
    ) -> Option<Vec<CurveSpan>> {
        if input.len() != self.input_count {
            return None;
        }
        let mut spans = try_vec(self.spans.len())?;
        // Already in Bézier form: no arithmetic, no error arrays, no knot insertion.
        if self.insertions.is_empty() {
            for &(lo, hi, t0, t1) in &self.spans {
                spans.push(CurveSpan {
                    t0,
                    t1,
                    points: input.get(lo..hi)?.to_vec(),
                    err_xyz: init_xyz,
                    err_w: init_w,
                });
            }
            return Some(spans);
        }
        let mut work = try_vec(input.len().checked_add(self.insertions.len())?)?;
        work.extend(input.into_iter().map(|h| (h, init_xyz, init_w)));
        for (lo, alphas) in &self.insertions {
            let k = lo.checked_add(alphas.len())?;
            let k_pole = *work.get(k)?;
            // Shift the unaffected suffix once. Then blend right-to-left, so both
            // operands are still the coefficients from BEFORE this insertion.
            work.insert(k, k_pole);
            for (j, &alpha) in alphas.iter().enumerate().rev() {
                let prev = lo.checked_add(j)?;
                let (a, ea_x, ea_w) = *work.get(prev)?;
                let i = prev.checked_add(1)?;
                let (b, eb_x, eb_w) = *work.get(i)?;
                let mut h = [0.0; 4];
                let mut mag = 0.0_f64;
                for ((hk, &ak), &bk) in h.iter_mut().take(3).zip(&a).zip(&b) {
                    *hk = (1.0 - alpha) * ak + alpha * bk;
                    mag = mag.max(ak.abs() + bk.abs());
                }
                h[3] = if unit {
                    1.0
                } else {
                    (1.0 - alpha) * a[3] + alpha * b[3]
                };
                let ex = next_up(
                    ea_x.max(eb_x) + next_up(12.0 * f64::EPSILON * mag + f64::MIN_POSITIVE),
                );
                let ew = if unit {
                    0.0
                } else {
                    next_up(
                        ea_w.max(eb_w)
                            + next_up(
                                12.0 * f64::EPSILON * (a[3].abs() + b[3].abs()) + f64::MIN_POSITIVE,
                            ),
                    )
                };
                *work.get_mut(i)? = (h, ex, ew);
            }
        }
        for &(lo, hi, t0, t1) in &self.spans {
            let row = work.get(lo..hi)?;
            let mut points = try_vec(row.len())?;
            let (mut err_xyz, mut err_w) = (0.0_f64, 0.0_f64);
            for &(h, ex, ew) in row {
                points.push(h);
                err_xyz = err_xyz.max(ex);
                err_w = err_w.max(ew);
            }
            spans.push(CurveSpan {
                t0,
                t1,
                points,
                err_xyz,
                err_w,
            });
        }
        Some(spans)
    }
}

// ---------------------------------------------------------------------------
// Grid, bounding box, and small vector helpers

fn knot_merge_eps(lo: f64, hi: f64) -> f64 {
    let scale = (hi - lo).abs().max(lo.abs()).max(hi.abs()).max(1.0);
    64.0 * f64::EPSILON * scale
}

fn build_common_grid_checked(
    lo: f64,
    hi: f64,
    pieces_a: &[BezCell],
    pieces_b: &[BezCell],
    is_u: bool,
    eps: f64,
) -> (Vec<f64>, bool) {
    let mut raw = vec![lo, hi];
    let mut dropped_or_merged = false;
    for p in pieces_a.iter().chain(pieces_b.iter()) {
        let (p0, p1) = if is_u { (p.u0, p.u1) } else { (p.v0, p.v1) };
        if p0 > lo && p0 < hi {
            if p0 <= lo + eps || p0 >= hi - eps {
                dropped_or_merged = true;
            } else {
                raw.push(p0);
            }
        }
        if p1 > lo && p1 < hi {
            if p1 <= lo + eps || p1 >= hi - eps {
                dropped_or_merged = true;
            } else {
                raw.push(p1);
            }
        }
    }
    raw.sort_by(f64::total_cmp);
    let mut merged: Vec<f64> = Vec::new();
    for x in raw {
        match merged.last_mut() {
            Some(prev) if (x - *prev).abs() <= eps => {
                if x != *prev {
                    dropped_or_merged = true;
                }
                // Keep exact domain endpoint `hi` if `x` is the upper endpoint.
                if x == hi {
                    *prev = hi;
                }
            }
            _ => merged.push(x),
        }
    }
    if let Some(first) = merged.first_mut() {
        *first = lo;
    }
    if let Some(last) = merged.last_mut() {
        *last = hi;
    }
    (merged, dropped_or_merged)
}

fn find_piece_at(pieces: &[BezCell], u: f64, v: f64) -> Option<&BezCell> {
    if let Some(p) = pieces
        .iter()
        .find(|p| p.u0 <= u && u <= p.u1 && p.v0 <= v && v <= p.v1)
    {
        return Some(p);
    }
    // Nearest piece fallback for 1-ulp boundary drift.
    let mut best: Option<(&BezCell, f64)> = None;
    for p in pieces {
        let du = (p.u0 - u).max(u - p.u1).max(0.0);
        let dv = (p.v0 - v).max(v - p.v1).max(0.0);
        let d = du + dv;
        match best {
            Some((_, bd)) if d >= bd => {}
            _ => best = Some((p, d)),
        }
    }
    best.map(|(p, _)| p)
}

fn cell_bounds(cell: &BezCell) -> Option<([f64; 6], f64)> {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    let mut mag = 0.0_f64;
    for h in &cell.c {
        if !(h[3].is_finite() && h[3] > 0.0) {
            return None;
        }
        let inv_w = 1.0 / h[3];
        for ((l, u), &hc) in lo.iter_mut().zip(hi.iter_mut()).zip(h.iter().take(3)) {
            let x = hc * inv_w;
            if !x.is_finite() {
                return None;
            }
            *l = l.min(x);
            *u = u.max(x);
            mag = mag.max(x.abs());
        }
    }
    Some(([lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]], mag))
}

fn net_bounds(pieces: &[BezCell]) -> Option<([f64; 6], f64)> {
    net_bounds_with(pieces, |_| {})
}

fn net_bounds_with(
    pieces: &[BezCell],
    mut seen_piece: impl FnMut([f64; 6]),
) -> Option<([f64; 6], f64)> {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    let mut mag = 0.0_f64;
    for p in pieces {
        let (b, m) = cell_bounds(p)?;
        seen_piece(b);
        for ((l, u), (&bl, &bh)) in lo
            .iter_mut()
            .zip(hi.iter_mut())
            .zip(b.iter().take(3).zip(b.iter().skip(3)))
        {
            *l = l.min(bl);
            *u = u.max(bh);
        }
        mag = mag.max(m);
    }
    if !lo[0].is_finite() {
        return None;
    }
    Some(([lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]], mag))
}

fn boxes_disjoint(a: &[f64; 6], b: &[f64; 6], pad: f64) -> bool {
    a[3] + pad < b[0]
        || b[3] + pad < a[0]
        || a[4] + pad < b[1]
        || b[4] + pad < a[1]
        || a[5] + pad < b[2]
        || b[5] + pad < a[2]
}

fn clamp_bounds(x: f64, lo: f64, hi: f64) -> f64 {
    if x < lo {
        lo
    } else if x > hi {
        hi
    } else {
        x
    }
}

fn add3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale3(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn norm3(a: [f64; 3]) -> f64 {
    let m = a[0].abs().max(a[1].abs()).max(a[2].abs());
    if !(m > 0.0 && m.is_finite()) {
        return m;
    }
    let (x, y, z) = (a[0] / m, a[1] / m, a[2] / m);
    m * (x * x + y * y + z * z).sqrt()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::math::det;
    use crate::nurbs::math::CPoint;

    /// Two bilinear sheets over the unit square with 300 u-spans (past the raw witness's 256
    /// knots): A flat at z = 0, B a zigzag whose interior rows stand at z = +-1, so their boxes
    /// overlap. At the probe (0.5, 0.5) A is at z = 0 and B is at z = +-1 (u = 0.5 is the knot
    /// of row 150, at +1), 1.0 apart against a tolerance of about 1e-6: the float probe excludes
    /// whole identity, and full coincidence is refused. A against itself has every probe pair at
    /// distance 0, so the probe excludes nothing and the exact path still certifies it.
    #[test]
    fn densely_knotted_sheets_apart_at_a_probe_are_not_whole_identity() {
        let n = 300;
        let mut uk = vec![0.0];
        uk.extend((0..=n).map(|i| i as f64 / n as f64));
        uk.push(1.0);
        let vk = vec![0.0, 0.0, 1.0, 1.0];
        let sheet = |z: &dyn Fn(usize) -> f64| {
            let rows = (0..=n)
                .map(|i| {
                    let x = i as f64 / n as f64;
                    vec![[x, 0.0, z(i)], [x, 1.0, z(i)]]
                })
                .collect();
            make_nurb(1, 1, uk.clone(), vk.clone(), rows)
        };
        let flat = sheet(&|_| 0.0);
        let zigzag = sheet(&|i| {
            if i == 0 || i == n {
                0.0
            } else if i % 2 == 0 {
                1.0
            } else {
                -1.0
            }
        });
        let (a, b) = (
            SurfaceNet::from_nurb(&flat).unwrap(),
            SurfaceNet::from_nurb(&zigzag).unwrap(),
        );
        let identity = AffineMap {
            swap_uv: false,
            au: 1.0,
            bu: 0.0,
            av: 1.0,
            bv: 0.0,
        };
        let pad = 1024.0 * f64::EPSILON;
        assert!(fp_map_has_point_mismatch(&a, &b, identity, pad));
        assert!(!fp_map_has_point_mismatch(&a, &a, identity, pad));
        assert_eq!(certify_nurbs_full_coincidence(&flat, &zigzag, true), None);
        assert_eq!(
            certify_nurbs_full_coincidence(&flat, &flat, true),
            Some(true)
        );
    }

    #[test]
    fn cached_proposal_boxes_preserve_affine_candidate_order() {
        let s = wavy_cubic_nurb();
        let a = SurfaceNet::from_nurb(&s).unwrap();
        let b = a.restrict_to_domain([0.125, 0.75, 1.125, 1.75]).unwrap();
        let prepare = |net: &SurfaceNet| {
            let mut boxes = Vec::new();
            let (hull, mag) = net_bounds_with(&net.pieces, |bx| boxes.push(bx)).unwrap();
            assert_eq!(net_bounds(&net.pieces), Some((hull, mag)));
            (boxes, mag)
        };
        let (box_a, mag_a) = prepare(&a);
        let (box_b, mag_b) = prepare(&b);
        let mag = mag_a.max(mag_b).max(1.0);
        let pad = 1024.0 * f64::EPSILON * mag;
        let original = propose_subpatch_maps(&a, &b, mag, pad, [None; 2]);
        let cached = propose_subpatch_maps(&a, &b, mag, pad, [Some(&box_a), Some(&box_b)]);
        assert!(
            !original.is_empty(),
            "the fixture must propose a subpatch map"
        );
        assert_eq!(original, cached);
    }

    #[test]
    fn axis_extraction_reuses_only_knot_fractions_not_homogeneous_error() {
        // Quadratic with a simple knot at 1/2. Inserting it once must blend
        // P1 and P2 into the shared tip of both spans at exactly 1/2.
        let k = [0., 0., 0., 0.5, 1., 1., 1.];
        let plan = AxisExtraction::new(&k, 2, 4).unwrap();
        let poles = vec![
            [0., 1., 0., 1.],
            [2., 2., 0., 2.],
            [6., 4., 0., 4.],
            [8., 8., 0., 8.],
        ];
        let a = plan.apply(poles.clone(), 0., 0., false).unwrap();
        let b = plan.apply(poles, 2., 3., false).unwrap();
        for row in [&a, &b] {
            assert_eq!(row.len(), 2);
            assert_eq!(row[0].points[2], [4., 3., 0., 3.]);
            assert_eq!(row[1].points[0], row[0].points[2]);
            assert_eq!(row[0].t1, row[1].t0);
        }
        assert!(a[0].err_xyz < b[0].err_xyz && a[0].err_w < b[0].err_w);
        assert!(b[0].err_xyz >= 2. && b[0].err_w >= 3.);
    }

    #[test]
    fn p8_deferred_prefix_preserves_first_success_boolean() {
        // Exhaust all 4-map sequences of None, Partial, Full and their legal
        // defer masks. An ordinary partial must veto any later full; an
        // earlier deferred partial must veto it upon the exact prefix replay.
        for code in 0usize..81 {
            let outcomes = [code % 3, code / 3 % 3, code / 9 % 3, code / 27 % 3];
            let original = outcomes.into_iter().find(|&v| v != 0) == Some(2);
            for mask in 0usize..16 {
                if outcomes
                    .iter()
                    .enumerate()
                    .any(|(i, &v)| v == 2 && (mask & (1 << i)) != 0)
                {
                    continue;
                }
                let mut deferred = Vec::new();
                let mut result = None;
                for (i, &v) in outcomes.iter().enumerate() {
                    if (mask & (1 << i)) != 0 {
                        deferred.push(v);
                    } else if v != 0 {
                        result = Some(p8_restore_prefix(v, v == 2, &deferred, |&v| {
                            (v != 0).then_some(v)
                        }));
                        break;
                    }
                }
                assert_eq!(result == Some(2), original, "code={code}, mask={mask}");
            }
        }
    }

    /// Builds a non-rational clamped B-spline surface from grid `pts[i][j]` (`nu x nv`).
    fn make_nurb(
        p: usize,
        q: usize,
        u_knots: Vec<f64>,
        v_knots: Vec<f64>,
        pts: Vec<Vec<[f64; 3]>>,
    ) -> NurbSurface {
        let net: Vec<Vec<CPoint>> = pts
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|[x, y, z]| CPoint { x, y, z, w: NOW })
                    .collect()
            })
            .collect();
        NurbSurface::new(net, p, q, u_knots, v_knots).unwrap()
    }

    /// Builds a rational clamped B-spline surface from Cartesian poles and positive weights.
    fn make_rat_nurb(
        p: usize,
        q: usize,
        u_knots: Vec<f64>,
        v_knots: Vec<f64>,
        pts: Vec<Vec<[f64; 3]>>,
        weights: Vec<Vec<f64>>,
    ) -> NurbSurface {
        let net: Vec<Vec<CPoint>> = pts
            .into_iter()
            .zip(weights)
            .map(|(prow, wrow)| {
                prow.into_iter()
                    .zip(wrow)
                    .map(|([x, y, z], w)| CPoint {
                        x: x * w,
                        y: y * w,
                        z: z * w,
                        w,
                    })
                    .collect()
            })
            .collect();
        NurbSurface::new(net, p, q, u_knots, v_knots).unwrap()
    }

    /// Two bicubic sheets with 40 x 4 spans that differ by about 1e-9 at every pole (two lofts
    /// through the same sections, built apart), and their exact check under the identity map.
    /// 1e-9 is inside the floating probe's tolerance, so no cell is ruled out before its exact
    /// restriction, and none is identical. Asked only whether every cell is identical
    /// (`base_coincidence_check`), the check stops at the first cell: one unit of exact work,
    /// where the partial-coincidence map restricts all 160. Against itself every cell is
    /// restricted and identical, and a cancelled caller gets `None` before any. A denser pair is
    /// rejected earlier still, by the exact point witness the boolean's question runs past the
    /// original knot bound.
    #[test]
    fn near_identical_many_span_sheets_stop_at_the_first_unequal_cell() {
        let clamped = |spans: usize| {
            let mut k = vec![0.0; 4];
            k.extend((1..spans).map(|i| i as f64 / spans as f64));
            k.extend([1.0; 4]);
            k
        };
        let sheet_of = |spans: usize, eps: f64| {
            let rows = (0..spans + 3)
                .map(|i| {
                    (0..7_u8)
                        .map(|j| {
                            let (x, y) = (i as f64, f64::from(j));
                            let z = 0.3 * x - 0.004 * x * x + 0.1 * y * y;
                            [x, y, z + eps * (1.0 + x + y) / 3.0]
                        })
                        .collect()
                })
                .collect();
            make_nurb(3, 3, clamped(spans), clamped(4), rows)
        };
        let (a, b) = (sheet_of(40, 0.0), sheet_of(40, 1e-9));
        let (na, nb) = (
            SurfaceNet::from_nurb(&a).unwrap(),
            SurfaceNet::from_nurb(&b).unwrap(),
        );
        let (ea, eb) = (
            ExactNet::from_surface_net(&na, &ExactWork::unlimited()).unwrap(),
            ExactNet::from_surface_net(&nb, &ExactWork::unlimited()).unwrap(),
        );
        let identity = ExactAffineMap::identity(false);
        let pad = 1024.0 * f64::EPSILON * 50.0;
        let spent = |b_fp: &SurfaceNet, b_ex: &ExactNet, stop: bool, cancel: bool| {
            let work = ExactWork {
                left: core::cell::Cell::new(MAX_EXACT_WORK),
                cancelled: &|| cancel,
                stopped: &|| false,
                direction_tests: &|_| {},
            };
            let cert =
                exact_certify_with_map(&na, &ea, b_ex, &identity, Some((b_fp, pad)), &work, stop);
            (
                cert.map(|c| c.all_overlap_identical),
                MAX_EXACT_WORK - work.left.get(),
            )
        };
        assert_eq!(spent(&nb, &eb, true, false), (None, 1));
        assert_eq!(spent(&nb, &eb, false, false), (None, 160));
        assert_eq!(spent(&na, &ea, true, false), (Some(true), 160));
        assert_eq!(spent(&na, &ea, true, true), (None, 0));
        assert_eq!(certify_nurbs_full_coincidence(&a, &b, true), None);
        assert_eq!(certify_nurbs_full_coincidence(&a, &a, true), Some(true));

        // With 400 spans (411 knots, past the old 256-knot bound) the exact point witness still
        // runs, and it rejects the map before either net is decomposed exactly.
        let (a, b) = (sheet_of(400, 0.0), sheet_of(400, 1e-9));
        let (na, nb) = (
            SurfaceNet::from_nurb(&a).unwrap(),
            SurfaceNet::from_nurb(&b).unwrap(),
        );
        let (ra, rb) = (na.raw_net.as_ref().unwrap(), nb.raw_net.as_ref().unwrap());
        let dom = |d: [f64; 4]| d.map(|x| ExactRat::from_f64(x).unwrap());
        let witness = |max_knots| {
            raw_map_has_point_mismatch(
                ra,
                rb,
                &identity,
                &dom(na.domain),
                &dom(nb.domain),
                max_knots,
            )
        };
        assert_eq!(witness(MAX_RAW_WITNESS_KNOTS_BOOLEAN), Some(true));
        assert_eq!(witness(MAX_RAW_WITNESS_KNOTS), None);
        assert_eq!(
            certify_nurbs_full_coincidence_cancellable(&a, &b, true, &|| false, &|| false, &|_| {}),
            None
        );
    }

    /// Only the boolean's question (`BooleanQuestion`) is limited. A 40 x 4 span sheet against
    /// itself, with the structural shortcut off so the exact proof runs, needs 320 units of exact
    /// work (160 pieces decomposed per net) before its 160 cells. Asked as the boolean's question
    /// with a budget of 100 units it is not certified; asked by any other caller (surface
    /// intersection, Midsurface) it is certified as before, every cell identical.
    #[test]
    fn only_the_boolean_question_has_a_work_limit() {
        let mut knots = vec![0.0; 4];
        knots.extend((1..40).map(|i| f64::from(i) / 40.0));
        knots.extend([1.0; 4]);
        let rows = (0..43_u8)
            .map(|i| {
                (0..7_u8)
                    .map(|j| {
                        let (x, y) = (f64::from(i), f64::from(j));
                        [x, y, 0.3 * x - 0.004 * x * x + 0.1 * y * y]
                    })
                    .collect()
            })
            .collect();
        let v_knots = vec![0.0, 0.0, 0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0, 1.0, 1.0];
        let net = SurfaceNet::from_nurb(&make_nurb(3, 3, knots, v_knots, rows)).unwrap();
        let limited = BooleanQuestion {
            cancelled: &|| false,
            stopped: &|| false,
            budget: 100,
            direction_tests: &|_| {},
        };
        let ample = BooleanQuestion {
            cancelled: &|| false,
            stopped: &|| false,
            budget: MAX_EXACT_WORK,
            direction_tests: &|_| {},
        };
        let ask = |question| {
            certify_bspline_coincidence_inner(&net, &net, false, Some(true), question)
                .map(|c| c.all_overlap_identical)
        };
        assert_eq!(ask(Some(&limited)), None);
        assert_eq!(ask(Some(&ample)), Some(true));
        assert_eq!(ask(None), Some(true));
        let unlimited =
            certify_bspline_coincidence_exact(&net, &net).map(|c| c.all_overlap_identical);
        assert_eq!(unlimited, Some(true));
    }

    /// Cancel is seen in every step of the exact proof (#42833). Two rational strips lie on each
    /// other over four of their six spans and run on past each other, one at each end, so the
    /// proof splits both nets, multiplies out the shared cells and shows that the ends can't meet.
    /// Whichever of its looks for Cancel first finds it, the proof answers "not certified" after a
    /// handful of further looks, and it looks many times for each unit of work.
    #[test]
    fn a_cancelled_overlap_proof_stops_at_the_next_look() {
        let strip = |first: u8| {
            let row = |i: u8| {
                let pole = |j: u8| [f64::from(i), f64::from(j), 0.125 * f64::from(i % 3 + j % 2)];
                (0..4).map(pole).collect::<Vec<_>>()
            };
            let mut knots = vec![f64::from(first)];
            knots.extend((first..=first + 6).map(f64::from));
            knots.push(f64::from(first + 6));
            make_rat_nurb(
                1,
                3,
                knots,
                vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                (first..=first + 6).map(row).collect(),
                vec![vec![1.0, 1.125, 1.125, 1.0]; 7],
            )
        };
        let (a, b) = (strip(0), strip(2));
        let ask = |stop_at: u32| {
            let (looks, units) = (core::cell::Cell::new(0_u32), core::cell::Cell::new(0_u32));
            let told = certify_nurbs_full_coincidence_cancellable(
                &a,
                &b,
                false,
                &|| {
                    units.set(units.get() + 1);
                    false
                },
                &|| {
                    looks.set(looks.get() + 1);
                    looks.get() >= stop_at
                },
                &|_| {},
            );
            (told, looks.get(), units.get())
        };
        let (told, looks, units) = ask(u32::MAX);
        assert_eq!(told, Some(true));
        assert!(looks > 40 * units, "{looks} looks in {units} units of work");
        for stop_at in 1..=looks {
            let (told, asked, _) = ask(stop_at);
            assert_eq!(told, None, "stopped at look {stop_at} of {looks}");
            assert!(
                asked < stop_at + 40,
                "stopped at {stop_at}, asked {asked} times"
            );
        }
    }

    fn wavy_cubic_nurb() -> NurbSurface {
        let u_knots = vec![0.0, 0.0, 0.0, 0.0, 0.25, 0.75, 1.0, 1.0, 1.0, 1.0];
        let v_knots = vec![1.0, 1.0, 1.0, 1.0, 1.5, 2.0, 2.0, 2.0, 2.0];
        let mut pts = Vec::new();
        for i in 0..6 {
            let mut row = Vec::new();
            let x = -10.0 + 4.0 * f64::from(i);
            for j in 0..5 {
                let y = -8.0 + 4.0 * f64::from(j);
                let z = 3.0
                    + 1.5 * det::sin(0.25 * x + 0.1 * y)
                    + 0.7 * det::cos(0.3 * y - 0.15 * x)
                    + 0.02 * x * y;
                row.push([x, y, z]);
            }
            pts.push(row);
        }
        make_nurb(3, 3, u_knots, v_knots, pts)
    }

    fn transform_nurb_dihedral(
        sur: &NurbSurface,
        swap_uv: bool,
        flip_u: bool,
        flip_v: bool,
        u_scale: f64,
        u_shift: f64,
        v_scale: f64,
        v_shift: f64,
    ) -> NurbSurface {
        let (p, q) = sur.degrees();
        let raw_net: Vec<Vec<CPoint>> = sur.rows().map(<[CPoint]>::to_vec).collect();
        let nu = raw_net.len();
        let nv = raw_net[0].len();
        let mut uk: Vec<f64> = sur.u_knots().to_vec();
        let mut vk: Vec<f64> = sur.v_knots().to_vec();
        let mut net = raw_net;
        if flip_u {
            net.reverse();
            uk = uk.into_iter().rev().map(|k| -k).collect();
        }
        if flip_v {
            for row in &mut net {
                row.reverse();
            }
            vk = vk.into_iter().rev().map(|k| -k).collect();
        }
        let (p, q, uk, vk, net) = if swap_uv {
            let mut t = vec![vec![CPoint::default(); nu]; nv];
            for i in 0..nu {
                for j in 0..nv {
                    t[j][i] = net[i][j];
                }
            }
            (q, p, vk, uk, t)
        } else {
            (p, q, uk, vk, net)
        };
        let uk: Vec<f64> = uk.into_iter().map(|k| k * u_scale + u_shift).collect();
        let vk: Vec<f64> = vk.into_iter().map(|k| k * v_scale + v_shift).collect();
        NurbSurface::new(net, p, q, uk, vk).unwrap()
    }

    #[test]
    fn all_eight_dihedral_orientations_and_affine_domains_certify_exact_identity() {
        let a = wavy_cubic_nurb();
        for swap_uv in [false, true] {
            for flip_u in [false, true] {
                for flip_v in [false, true] {
                    let b =
                        transform_nurb_dihedral(&a, swap_uv, flip_u, flip_v, 2.5, 3.0, 0.5, -7.0);
                    assert_eq!(
                        certify_nurbs_full_coincidence(&a, &b, true),
                        Some(true),
                        "failed for swap_uv={swap_uv} flip_u={flip_u} flip_v={flip_v}"
                    );
                    assert_eq!(
                        certify_nurbs_full_coincidence(&a, &b, false),
                        Some(true),
                        "partial failed for swap_uv={swap_uv} flip_u={flip_u} flip_v={flip_v}"
                    );
                }
            }
        }
    }

    #[test]
    fn rational_scaled_weights_degree_elevated_and_swapped_certifies_exact_identity() {
        // Exact dyadic rational bicubic (degree 3 -> 4 elevation uses exact 1/4, 2/4, 3/4).
        let u_knots = vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
        let v_knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let mut pts = Vec::new();
        let mut ws = Vec::new();
        for i in 0..5 {
            let mut prow = Vec::new();
            let mut wrow = Vec::new();
            for j in 0..4 {
                let x = f64::from(i) * 2.0;
                let y = f64::from(j) * 3.0;
                let z = 1.0 + 0.25 * (x - 2.0) * (x - 2.0) - 0.5 * y + 0.125 * x * y;
                prow.push([x, y, z]);
                wrow.push(0.75 + 0.25 * f64::from(i) + 0.125 * f64::from(j));
            }
            pts.push(prow);
            ws.push(wrow);
        }
        let a = make_rat_nurb(
            3,
            3,
            u_knots.clone(),
            v_knots.clone(),
            pts.clone(),
            ws.clone(),
        );
        // Scale all weights by exact dyadic 3.5, elevate u-degree 3->4, swap u<->v, flip u, remap knots.
        let ws_scaled: Vec<Vec<f64>> = ws
            .iter()
            .map(|r| r.iter().map(|&w| 3.5 * w).collect())
            .collect();
        let b_scaled = make_rat_nurb(3, 3, u_knots, v_knots, pts, ws_scaled);
        let b_elev = crate::nurbs::srf_tool::p2::elevate_degree(
            &b_scaled,
            1,
            crate::nurbs::srf_basic::Direction::U,
        )
        .unwrap();
        let b_swapped = transform_nurb_dihedral(&b_elev, true, true, false, 3.0, -2.0, 0.5, 4.0);
        assert_eq!(
            certify_nurbs_full_coincidence(&a, &b_swapped, true),
            Some(true)
        );
    }

    #[test]
    fn reparameterized_subpatch_certifies_via_stage2_and_not_whole_surface() {
        // 1. Dyadic sub-patch [0.0, 0.5] x [1.0, 1.5] on [0, 0.5, 1] x [1, 1.5, 2]:
        //    only inserts 0.5 and 1.5 (pure divisions by powers of 2 -> zero f64 rounding!),
        //    then applies dihedral swap/flip/affine remap -> Stage 2 ExactRat certifies!
        let u_knots = vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
        let v_knots = vec![1.0, 1.0, 1.0, 1.0, 1.5, 2.0, 2.0, 2.0, 2.0];
        let mut pts = Vec::new();
        for i in 0..5 {
            let mut row = Vec::new();
            let x = -8.0 + 4.0 * f64::from(i);
            for j in 0..5 {
                let y = -8.0 + 4.0 * f64::from(j);
                let z = 3.0 + 0.0625 * x * x - 0.03125 * y * y + 0.03125 * x * y;
                row.push([x, y, z]);
            }
            pts.push(row);
        }
        let a = make_nurb(3, 3, u_knots, v_knots, pts);
        let sub = crate::nurbs::srf_tool::p1::extract_patch(
            &a,
            crate::nurbs::geom::Rectangle {
                ul: 0.0,
                ur: 0.5,
                vb: 1.0,
                vt: 1.5,
            },
        )
        .unwrap();
        let sub_reparam = transform_nurb_dihedral(&sub, true, true, false, 1.0, 5.0, 2.0, -3.0);
        assert_eq!(
            certify_nurbs_full_coincidence(&a, &sub_reparam, false),
            Some(true)
        );
        // A proper sub-patch must NOT certify as `whole_surface == true`.
        assert_eq!(certify_nurbs_full_coincidence(&a, &sub_reparam, true), None);

        // 2. Non-dyadic knot vector [0, 0.25, 0.75, 1]: `extract_patch` divides by 0.75 (1/3),
        //    introducing ~1e-16 f64 rounding, so ExactRat Tier 1 correctly rejects exact identity
        //    while Tier 2 certifies within 1e-12!
        let u_nd = vec![0.0, 0.0, 0.0, 0.0, 0.25, 0.75, 1.0, 1.0, 1.0, 1.0];
        let v_nd = vec![1.0, 1.0, 1.0, 1.0, 1.5, 2.0, 2.0, 2.0, 2.0];
        let mut pts_nd = Vec::new();
        for i in 0..6 {
            let mut row = Vec::new();
            let x = -8.0 + 4.0 * f64::from(i);
            for j in 0..5 {
                let y = -8.0 + 4.0 * f64::from(j);
                let z = 3.0 + 0.0625 * x * x - 0.03125 * y * y + 0.03125 * x * y;
                row.push([x, y, z]);
            }
            pts_nd.push(row);
        }
        let a_nd = make_nurb(3, 3, u_nd, v_nd, pts_nd);
        let sub_nd = crate::nurbs::srf_tool::p1::extract_patch(
            &a_nd,
            crate::nurbs::geom::Rectangle {
                ul: 0.25,
                ur: 0.75,
                vb: 1.25,
                vt: 1.75,
            },
        )
        .unwrap();
        let sub_nd_reparam =
            transform_nurb_dihedral(&sub_nd, true, true, false, 1.0, 5.0, 2.0, -3.0);
        assert_eq!(
            certify_nurbs_full_coincidence(&a_nd, &sub_nd_reparam, false),
            None
        );
        let bound = certify_nurbs_within_tolerance(&a_nd, &sub_nd_reparam, 1e-12, false).unwrap();
        assert!(bound <= 1e-12, "expected tight Tier-2 bound, got {bound:e}");
    }

    #[test]
    fn partial_coincidence_c2_peel_fixture_preserves_peel_line_and_rejects_full_coincidence() {
        // S1(u, v) = (u, v, 0.2 u^3 - 0.1 u v + 0.15 v^3) on [0, 1]^2
        // S2(u, v) = S1(u, v) + (0, 0, (u - 0.5)_+^3) on [0, 1]^2 (C^2 peel at u = 0.5).
        // Represent both on exact clamped cubic knot vector [0,0,0,0, 0.5, 1,1,1,1] in u and
        // [0,0,0,0, 1,1,1,1] in v. Note on [0, 0.5] and [0.5, 1]:
        //   (u - 0.5)_+^3 has B-spline coefficient 0 on all basis functions except the last one
        //   (i = 4, Greville = 1.0), where N_{4,3}(u) = ((u - 0.5)/0.5)^3 = 8 (u - 0.5)_+^3!
        //   So adding +0.125 to z of control row i = 4 gives EXACTLY (u - 0.5)_+^3!
        let uk = vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
        let vk = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        // Greville abscissae for uk: [0, 1/6, 1/2, 5/6, 1], for vk: [0, 1/3, 2/3, 1].
        let gu = [0.0, 1.0 / 6.0, 0.5, 5.0 / 6.0, 1.0];
        let gv = [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0];
        let mut pts1 = Vec::new();
        for &u in &gu {
            let mut row = Vec::new();
            for &v in &gv {
                let z = 0.2 * u * u * u - 0.1 * u * v + 0.15 * v * v * v;
                row.push([u, v, z]);
            }
            pts1.push(row);
        }
        let mut pts2 = pts1.clone();
        for p in &mut pts2[4] {
            p[2] += 0.125; // Exact + (u - 0.5)_+^3!
        }
        let s1 = make_nurb(3, 3, uk.clone(), vk.clone(), pts1);
        let s2 = make_nurb(3, 3, uk, vk, pts2);
        let net1 = SurfaceNet::from_nurb(&s1).unwrap();
        let net2 = SurfaceNet::from_nurb(&s2).unwrap();

        // Must NOT qualify as full coincidence (neither exact nor tolerance).
        assert_eq!(certify_nurbs_full_coincidence(&s1, &s2, false), None);
        assert_eq!(certify_nurbs_within_tolerance(&s1, &s2, 1e-5, false), None);

        // Partial coincidence certifies [0, 0.5] Identical and [0.5, 1] GraphPeelApart!
        let cert = certify_bspline_coincidence(&net1, &net2).unwrap();
        assert!(!cert.all_overlap_identical);
        assert!(cert.all_overlap_resolved);
        assert!(cert.fully_resolved());
        assert_eq!(cert.cells.len(), 2);
        assert_eq!(cert.cells[0], vec![CellVerdict::Identical]);
        assert_eq!(cert.cells[1], vec![CellVerdict::GraphPeelApart]);

        let segs = cert.boundary_segments();
        assert_eq!(segs.len(), 4);
        // Must contain the exact peel line u = 0.5 running from (0.5, 0.0) to (0.5, 1.0).
        assert!(segs.iter().any(|s| {
            (s.start.0 - 0.5).abs() < 1e-12
                && (s.end.0 - 0.5).abs() < 1e-12
                && (s.start.1 - 0.0).abs() < 1e-12
                && (s.end.1 - 1.0).abs() < 1e-12
        }));
    }

    #[test]
    fn interior_exact_overlap_survives_different_face_corners() {
        // A and B disagree at all four face corners, but agree exactly on the
        // middle span [1/4, 3/4]. Rejecting each nonmatching span must not
        // reject the candidate map or omit either of the two peel proofs.
        let u = [0.0, 0.25, 0.75, 1.0];
        let uk = vec![0.0, 0.0, 0.25, 0.75, 1.0, 1.0];
        let vk = vec![0.0, 0.0, 1.0, 1.0];
        let make = |z: [f64; 4]| {
            let rows = u
                .into_iter()
                .zip(z)
                .map(|(x, h)| vec![[x, 0.0, h], [x, 1.0, h]])
                .collect();
            make_nurb(1, 1, uk.clone(), vk.clone(), rows)
        };
        let a = SurfaceNet::from_nurb(&make([0.0; 4])).unwrap();
        let b = SurfaceNet::from_nurb(&make([1.0, 0.0, 0.0, 1.0])).unwrap();
        let cert = certify_bspline_coincidence_exact(&a, &b).unwrap();
        assert!(cert.fully_resolved());
        assert_eq!(
            cert.cells,
            [
                vec![CellVerdict::GraphPeelApart],
                vec![CellVerdict::Identical],
                vec![CellVerdict::GraphPeelApart],
            ]
        );
    }

    #[test]
    fn adversarial_interior_unsampled_bump_and_proximity_are_not_exact_identity() {
        // 1. Interior spline bump: 7x7 bicubic net, identical on all 4 boundaries, center pole
        //    (3, 3) bumped by 5e-5 (above tol = 1e-5). Every span of the 4x4 grid lies inside the
        //    support of N_{3,3}(u) N_{3,3}(v), so ZERO spans coincide.
        let uk = vec![0.0, 0.0, 0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0, 1.0, 1.0];
        let vk = uk.clone();
        let mut pts_a = Vec::new();
        for i in 0..7 {
            let mut row = Vec::new();
            let u = f64::from(i) / 6.0;
            for j in 0..7 {
                let v = f64::from(j) / 6.0;
                row.push([u, v, 0.1 * det::sin(3.0 * u) * det::cos(3.0 * v)]);
            }
            pts_a.push(row);
        }
        let mut pts_b = pts_a.clone();
        pts_b[3][3][2] += 1e-3;
        let sa = make_nurb(3, 3, uk.clone(), vk.clone(), pts_a);
        let sb = make_nurb(3, 3, uk, vk, pts_b);
        let net_a = SurfaceNet::from_nurb(&sa).unwrap();
        let net_b = SurfaceNet::from_nurb(&sb).unwrap();
        assert!(certify_bspline_coincidence(&net_a, &net_b).is_none());
        // Peak bump is ~(4/6)^2 * 1e-3 ~ 4.4e-4 > tol = 1e-5 -> certified proximity MUST reject!
        assert!(certify_nurbs_within_tolerance(&sa, &sb, 1e-5, true).is_none());
        assert!(certify_nurbs_within_tolerance(&sa, &sb, 1e-5, false).is_none());

        // 2. Proximity counterexample: Delta(u, v) = eps * (1 - u^2) * (1 - v^2) on [-1, 1]^2
        //    with eps = 0.5 * tol (tol = 1e-5 => sup |Delta| = 5e-6).
        //    Exact quadratic Bernstein form of (1 - u^2) on [-1, 1] has coefficients [0, 2, 0].
        let qk = vec![-1.0, -1.0, -1.0, 1.0, 1.0, 1.0];
        let eps = 0.5e-5;
        let bu = [0.0, 2.0, 0.0];
        let bv = [0.0, 2.0, 0.0];
        let mut q_a = Vec::new();
        let mut q_b = Vec::new();
        for (i, &bui) in bu.iter().enumerate() {
            let mut ra = Vec::new();
            let mut rb = Vec::new();
            let x = -1.0 + (i as f64);
            for (j, &bvj) in bv.iter().enumerate() {
                let y = -1.0 + (j as f64);
                let z = 0.1 * x * y;
                ra.push([x, y, z]);
                rb.push([x, y, z + eps * bui * bvj]);
            }
            q_a.push(ra);
            q_b.push(rb);
        }
        let qa = make_nurb(2, 2, qk.clone(), qk.clone(), q_a);
        let qb = make_nurb(2, 2, qk.clone(), qk, q_b);
        let nqa = SurfaceNet::from_nurb(&qa).unwrap();
        let nqb = SurfaceNet::from_nurb(&qb).unwrap();
        // Exact identity MUST reject (Delta != 0)!
        assert!(certify_bspline_coincidence(&nqa, &nqb).is_none());
        assert!(certify_nurbs_full_coincidence(&qa, &qb, false).is_none());
        // Separate tolerance-proximity certifier accepts at tol = 1e-5 (true sup = 5e-6) and
        // rejects at tol = 4e-6 (< 5e-6)!
        let bound = certify_nurbs_within_tolerance(&qa, &qb, 1e-5, true).unwrap();
        assert!(
            (0.49e-5..=1e-5).contains(&bound),
            "expected tight upper bound in [5e-6, 1e-5], got {bound:e}"
        );
        assert!(certify_nurbs_within_tolerance(&qa, &qb, 4e-6, true).is_none());
    }

    #[test]
    fn base_coincidence_check_preserves_distance_contract_and_rejects_nonpositive_weights() {
        use crate::kernel::Kernel;
        use crate::nurbs::b_spline_surface::BSplineSurface;

        let k = Kernel::default();
        let a = wavy_cubic_nurb();
        let b = transform_nurb_dihedral(&a, true, true, false, 1.5, -2.0, 0.75, 4.0);
        let sa = Surface::from(BSplineSurface::from_nurb(a.clone(), false));
        let sb = Surface::from(BSplineSurface::from_nurb(b, false));
        assert!(is_exact_bspline_definition(&sa));
        assert!(is_exact_bspline_definition(&sb));

        // The exact witness sets the distance for a whole check, but overlap mode
        // keeps the existing unmeasured-distance sentinel.
        let c_whole = sa.base_coincidence_check(&k, &sb, 1e-5, true).unwrap();
        assert!(c_whole.are_coincident);
        assert_eq!(c_whole.max_distance, 0.0);

        let c_overlap = sa.base_coincidence_check(&k, &sb, 1e-5, false).unwrap();
        assert!(c_overlap.are_coincident);
        assert_eq!(c_overlap.max_distance, crate::math::BIG_DOUBLE);

        // Non-positive weight must be rejected by exact certification.
        let uk = vec![0.0, 0.0, 1.0, 1.0];
        let vk = vec![0.0, 0.0, 1.0, 1.0];
        let net_bad = vec![
            vec![
                CPoint {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    w: 1.0,
                },
                CPoint {
                    x: 0.0,
                    y: 1.0,
                    z: 0.0,
                    w: -0.5,
                },
            ],
            vec![
                CPoint {
                    x: 1.0,
                    y: 0.0,
                    z: 0.0,
                    w: 1.0,
                },
                CPoint {
                    x: 1.0,
                    y: 1.0,
                    z: 0.0,
                    w: 1.0,
                },
            ],
        ];
        if let Ok(bad_nurb) = NurbSurface::new(net_bad, 1, 1, uk, vk) {
            assert!(SurfaceNet::from_nurb(&bad_nurb).is_none());
        }
    }

    #[test]
    fn bernstein_ratios_enclose_exact_high_degree_coefficients() {
        let rows = pascal_u128(62).unwrap();
        let ratios = bern_product_ratios(31, 31).unwrap();
        for i in 0..=31 {
            for j in 0..=31 {
                let num = ExactRat::from_u128(rows[31][i] * rows[31][j]);
                let den = ExactRat::from_u128(rows[62][i + j]);
                let enclosure = ratios[i * 32 + j].bound;
                let lo = ExactRat::from_f64(enclosure.lo).unwrap().mul(&den).unwrap();
                let hi = ExactRat::from_f64(enclosure.hi).unwrap().mul(&den).unwrap();
                assert!(num.sub(&lo).unwrap().signum() >= 0);
                assert!(hi.sub(&num).unwrap().signum() >= 0);
            }
        }
    }

    /// A small floating-point bound does not certify exact coincidence.
    /// - Fast path: `A_ij = (1000 + i, j, 0)` vs `B = A + (2^-38, 0, 0)` -> REJECTED.
    /// - General path: `A = (16384 + 3u, 3v, 0)` deg (1,1) vs `B = A + (2^-30, 0, 0)` deg (3,3) -> REJECTED.
    /// - Extreme gauges: identical bilinear patches with weights `2^600` and `2^-600` -> CERTIFIED!
    #[test]
    fn p0_tier1_exact_identity_and_extreme_gauges() {
        let k1 = vec![0.0, 0.0, 1.0, 1.0];
        let shift_38 = det::powi(2.0, -38);
        let pts_a1 = vec![
            vec![[1000.0, 0.0, 0.0], [1000.0, 1.0, 0.0]],
            vec![[1001.0, 0.0, 0.0], [1001.0, 1.0, 0.0]],
        ];
        let pts_b1 = vec![
            vec![[1000.0 + shift_38, 0.0, 0.0], [1000.0 + shift_38, 1.0, 0.0]],
            vec![[1001.0 + shift_38, 0.0, 0.0], [1001.0 + shift_38, 1.0, 0.0]],
        ];
        let a1 = make_nurb(1, 1, k1.clone(), k1.clone(), pts_a1);
        let b1 = make_nurb(1, 1, k1.clone(), k1.clone(), pts_b1);
        assert_eq!(certify_nurbs_full_coincidence(&a1, &b1, true), None);
        assert_eq!(certify_nurbs_full_coincidence(&a1, &b1, false), None);

        // General path: deg (1,1) vs deg (3,3) shifted by 2^-30 at x = 16384.
        let shift_30 = det::powi(2.0, -30);
        let a2 = make_nurb(
            1,
            1,
            k1.clone(),
            k1.clone(),
            vec![
                vec![[16384.0, 0.0, 0.0], [16384.0, 3.0, 0.0]],
                vec![[16387.0, 0.0, 0.0], [16387.0, 3.0, 0.0]],
            ],
        );
        let k3 = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let pts_b2: Vec<Vec<[f64; 3]>> = (0..4)
            .map(|i| {
                (0..4)
                    .map(|j| [16384.0 + f64::from(i) + shift_30, f64::from(j), 0.0])
                    .collect()
            })
            .collect();
        let b2 = make_nurb(3, 3, k3.clone(), k3, pts_b2);
        assert_eq!(certify_nurbs_full_coincidence(&a2, &b2, true), None);
        assert_eq!(certify_nurbs_full_coincidence(&a2, &b2, false), None);

        // Extreme homogeneous gauges 2^600 and 2^-600 on identical bilinear patches.
        for exp in [600_i32, -600_i32] {
            let g = det::powi(2.0, exp);
            let pts = vec![
                vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
                vec![[2.0, 0.0, 0.0], [2.0, 1.0, 0.0]],
            ];
            let ws = vec![vec![g, g], vec![g, g]];
            let sa = make_rat_nurb(1, 1, k1.clone(), k1.clone(), pts.clone(), ws.clone());
            let sb = make_rat_nurb(1, 1, k1.clone(), k1.clone(), pts, ws);
            assert_eq!(
                certify_nurbs_full_coincidence(&sa, &sb, true),
                Some(true),
                "identical bilinear patches with gauge 2^{exp} must certify exact identity"
            );
        }
    }

    /// Doot Round 7b P0 #2:
    /// - C^2 peel with tiny offset `-2^-42` on `u <= 0` and `-2^-42 + 2^-30 u^3` on `u >= 0`
    ///   (real crossing at `u = 1/16`) MUST NOT certify either identical or `GraphPeelApart`.
    /// - Overhang fixture `A = (1024 + u, v, 0)` on `[0, 1]` vs `B = (1024 + u - 2^-38, v, 0)`
    ///   peeling with `z = (u - 1)(u - 1 - 2^-39)` on `[1, 1.5]` (crossing at `u_B = 1 + 2^-39`)
    ///   MUST NOT certify exact identity or global projection.
    #[test]
    fn p0_peel_and_overhang_crossings_are_never_lost() {
        // 1. C^2 peel counterexample.
        let uk = vec![-1.0, -1.0, -1.0, -1.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let vk = vec![0.0, 0.0, 1.0, 1.0];
        let gu = [-1.0, -2.0 / 3.0, 0.0, 2.0 / 3.0, 1.0];
        let delta = det::powi(2.0, -42);
        let k_peel = det::powi(2.0, -30);
        let mut pts_a = Vec::new();
        let mut pts_b = Vec::new();
        for (i, &u) in gu.iter().enumerate() {
            let x = 1024.0 + 3.0 * u;
            let zb = if i == 4 { -delta + k_peel } else { -delta };
            pts_a.push(vec![[x, 0.0, 0.0], [x, 1.0, 0.0]]);
            pts_b.push(vec![[x, 0.0, zb], [x, 1.0, zb]]);
        }
        let sa = make_nurb(3, 1, uk.clone(), vk.clone(), pts_a);
        let sb = make_nurb(3, 1, uk, vk.clone(), pts_b);
        let na = SurfaceNet::from_nurb(&sa).unwrap();
        let nb = SurfaceNet::from_nurb(&sb).unwrap();
        assert!(
            certify_bspline_coincidence(&na, &nb).is_none(),
            "offset C^2 peel with crossing at u=1/16 must NEVER certify exact coincidence"
        );

        // 2. Overhang fixture.
        let d_oh = det::powi(2.0, -38);
        let ka = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let pa = vec![
            vec![[1024.0, 0.0, 0.0], [1024.0, 1.0, 0.0]],
            vec![[1024.5, 0.0, 0.0], [1024.5, 1.0, 0.0]],
            vec![[1025.0, 0.0, 0.0], [1025.0, 1.0, 0.0]],
        ];
        // B on [0.5, 1.5] with double knot at 1.0: spans [0.5, 1.0] (z = 0) and [1.0, 1.5]
        // (z = (u - 1)(u - 1 - d_oh/2), Bernstein coeffs on [1, 1.5] are [0, -0.125*d_oh, 0.25*(1 - d_oh)]).
        let kb = vec![0.5, 0.5, 0.5, 1.0, 1.0, 1.5, 1.5, 1.5];
        let pb = vec![
            vec![[1024.5 - d_oh, 0.0, 0.0], [1024.5 - d_oh, 1.0, 0.0]],
            vec![[1024.75 - d_oh, 0.0, 0.0], [1024.75 - d_oh, 1.0, 0.0]],
            vec![[1025.0 - d_oh, 0.0, 0.0], [1025.0 - d_oh, 1.0, 0.0]],
            vec![
                [1025.25 - d_oh, 0.0, -0.125 * d_oh],
                [1025.25 - d_oh, 1.0, -0.125 * d_oh],
            ],
            vec![
                [1025.5 - d_oh, 0.0, 0.25 * (1.0 - d_oh)],
                [1025.5 - d_oh, 1.0, 0.25 * (1.0 - d_oh)],
            ],
        ];
        let oa = make_nurb(2, 1, ka, vk.clone(), pa);
        let ob = make_nurb(2, 1, kb, vk.clone(), pb);
        let noa = SurfaceNet::from_nurb(&oa).unwrap();
        let nob = SurfaceNet::from_nurb(&ob).unwrap();
        // ExactRat discovers the exact shifted map `u' = u + d_oh` where `[0.5 - d_oh, 1 - d_oh]`
        // genuinely coincides AND `[1 - d_oh, 1]` contains the crossing at `u_B = 1 + d_oh/2`, so
        // `[1 - d_oh, 1]` MUST be marked `Unresolved` (NEVER `Identical` or `GraphPeelApart`,
        // NEVER `fully_resolved()`!).
        if let Some(cert) = certify_bspline_coincidence(&noa, &nob) {
            assert!(
                !cert.all_overlap_identical && !cert.all_overlap_resolved && !cert.fully_resolved(),
                "crossing cell [1 - d_oh, 1] must remain Unresolved, never resolved!"
            );
            assert!(
                cert.cells
                    .iter()
                    .flatten()
                    .any(|&v| v == CellVerdict::Unresolved),
                "must explicitly report the Unresolved cell containing u_B = 1 + delta/2"
            );
        }

        // 3. Self-folding overhang: B matches A on [0, 1] and folds back over A on [1, 2]
        //    (`x = 1 - (u - 1)^2`, `z = (u - 1)(u - 1.5)`), crossing A at `(0.75, v, 0)`.
        //    Overhangs are NOT disjoint and projection is NOT univalent -> must NEVER resolve!
        let kf_a = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let pf_a = vec![
            vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            vec![[0.5, 0.0, 0.0], [0.5, 1.0, 0.0]],
            vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
        ];
        let kf_b = vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0];
        let pf_b = vec![
            vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            vec![[0.5, 0.0, 0.0], [0.5, 1.0, 0.0]],
            vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
            vec![[1.0, 0.0, -0.25], [1.0, 1.0, -0.25]],
            vec![[0.0, 0.0, 0.5], [0.0, 1.0, 0.5]],
        ];
        let fa = make_nurb(2, 1, kf_a, vk.clone(), pf_a);
        let fb = make_nurb(2, 1, kf_b, vk, pf_b);
        let nfa = SurfaceNet::from_nurb(&fa).unwrap();
        let nfb = SurfaceNet::from_nurb(&fb).unwrap();
        if let Some(cert) = certify_bspline_coincidence(&nfa, &nfb) {
            assert!(
                !cert.overhangs_disjoint && !cert.has_global_projection && !cert.fully_resolved(),
                "self-folding overhang crossing A must NEVER certify overhangs_disjoint or global projection"
            );
        }
    }

    #[test]
    fn rounded_restriction_cannot_certify_exact_coincidence() {
        let knots = vec![0.0, 0.0, 1.0, 1.0];
        let plane = |tilt: f64| {
            make_nurb(
                1,
                1,
                knots.clone(),
                knots.clone(),
                vec![
                    vec![[0.0, 0.0, 1.0], [0.0, 1.0, 1.0]],
                    vec![[1.0, 0.0, 1.0 + tilt], [1.0, 1.0, 1.0 + tilt]],
                ],
            )
        };
        let a = SurfaceNet::from_nurb(&plane(0.0)).unwrap();
        let b = SurfaceNet::from_nurb(&plane(f64::EPSILON)).unwrap();
        let domain = [0.0, 0.25, 0.0, 1.0];
        let a = a.restrict_to_domain(domain).unwrap();
        let b = b.restrict_to_domain(domain).unwrap();
        // These stored poles are identical after floating-point restriction, but the
        // defining planes are separated by exactly 2^-55 at u=1/8.
        assert_eq!(a.pieces[0].c, b.pieces[0].c);
        assert!(a.pieces[0].err_xyz > 0.0 && b.pieces[0].err_xyz > 0.0);
        assert!(certify_bspline_coincidence(&a, &b).is_none());
        assert!(certify_bspline_coincidence_exact(&a, &b).is_none());
        assert!(!exact_bezier_identical(&a.pieces[0], &b.pieces[0]));

        // Independently exercise the path with no retained source and with either
        // component of the rounding bound nonzero.
        let exact = SurfaceNet::from_nurb(&plane(0.0)).unwrap();
        let mut clean_cell = exact.pieces[0].clone();
        clean_cell.err_xyz = 0.0;
        clean_cell.err_w = 0.0;
        let as_net = |cell: BezCell| {
            SurfaceNet::from_pieces(
                1,
                1,
                knots.clone(),
                knots.clone(),
                [0.0, 1.0, 0.0, 1.0],
                vec![cell],
            )
            .unwrap()
        };
        // With no de Casteljau split, a proper clipped range must not just
        // relabel the unchanged poles as exact at the new endpoints.
        let mut relabeled = clean_cell.clone();
        relabeled.u0 = -1.0;
        let hi = 1.0 - f64::EPSILON / 2.0;
        assert!(restrict_cell(&relabeled, -1.0, hi, 0.0, 1.0).is_none());

        let clean_net = as_net(clean_cell.clone());
        assert!(exact_bezier_identical(&clean_cell, &clean_cell));
        assert!(certify_bspline_coincidence_exact(&clean_net, &clean_net).is_some());
        for (xyz, weight) in [(f64::EPSILON, 0.0), (0.0, f64::EPSILON)] {
            let mut uncertain = clean_cell.clone();
            uncertain.err_xyz = xyz;
            uncertain.err_w = weight;
            assert!(!exact_bezier_identical(&clean_cell, &uncertain));
            let net = as_net(uncertain);
            assert!(certify_bspline_coincidence(&clean_net, &net).is_none());
            assert!(certify_bspline_coincidence_exact(&clean_net, &net).is_none());
        }

        // A real clone, including a second restriction, retains the exact source
        // and is still certifiable despite positive floating-point error bounds.
        let inner = [0.0625, 0.2, 0.25, 0.75];
        let twice = a.restrict_to_domain(inner).unwrap();
        let once = exact.restrict_to_domain(inner).unwrap();
        assert!(certify_bspline_coincidence_exact(&twice, &once).is_some());
    }

    /// Doot Round 7b P0 #3: a positive-width sliver `[1, 1 + 2^-48]` whose outer edge sits `0.5`
    /// away from `B` MUST NOT be omitted by `restrict_to_domain` / Tier 2 proximity.
    #[test]
    fn p0_narrow_sliver_2_pow_neg_48_is_never_omitted() {
        let delta = det::powi(2.0, -48);
        let uk_a = vec![0.0, 0.0, 1.0, 1.0 + 2.0 * delta, 1.0 + 2.0 * delta];
        let vk = vec![0.0, 0.0, 1.0, 1.0];
        let pts_a = vec![
            vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
            vec![[1.0 + 2.0 * delta, 0.0, 1.0], [1.0 + 2.0 * delta, 1.0, 1.0]],
        ];
        let nurb_a = make_nurb(1, 1, uk_a, vk.clone(), pts_a);
        // Outward restriction MUST retain the positive-width sliver piece `[1, 1 + delta]`,
        // and Tier 2 proximity MUST reject!
        let nurb_b_unit = make_nurb(
            1,
            1,
            vk.clone(),
            vk.clone(),
            vec![
                vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
            ],
        );
        let src_a = SurfaceNet::from_nurb(&nurb_a)
            .unwrap()
            .restrict_to_domain_directed([0.0, 1.0 + delta, 0.0, 1.0], true)
            .unwrap();
        assert_eq!(
            src_a.pieces.len(),
            2,
            "narrow sliver [1, 1 + 2^-48] MUST be preserved as a piece"
        );
        let tgt_b = SurfaceNet::from_nurb(&nurb_b_unit).unwrap();
        assert!(
            certify_nets_within_tolerance(&src_a, &tgt_b, 1e-5, true).is_none(),
            "proximity A <-> B MUST reject when sliver [1, 1 + 2^-48] sits 0.5 away"
        );
        let uk_b = vec![-0.1, -0.1, 1.0, 1.0];
        let nurb_b = make_nurb(
            1,
            1,
            uk_b,
            vk,
            vec![
                vec![[-0.1, 0.0, 0.0], [-0.1, 1.0, 0.0]],
                vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
            ],
        );
        let tgt_b_ext = SurfaceNet::from_nurb(&nurb_b).unwrap();
        assert!(
            certify_nets_within_tolerance(&src_a, &tgt_b_ext, 1e-5, false).is_none(),
            "sliver [1, 1 + 2^-48] at distance 0.5 MUST NOT be omitted!"
        );
    }

    /// Doot Round 7c numerical fix: `bezier_distance_upper_bound` and `certify_nurbs_within_tolerance`
    /// must NOT underflow squared differences to `0.0` at `s = 2^-600` (`tol = s / 2`).
    #[test]
    fn bezier_distance_upper_bound_no_underflow_at_two_to_minus_600() {
        let s = det::powi(2.0, -600);
        let tol = 0.5 * s;
        let k1 = vec![0.0, 0.0, 1.0, 1.0];
        // 1. Constant-weight `A(u, v) = (s*u, s*v, 0)` vs `B(u, v) = (s*u, s*v, s)`.
        let a_tiny = make_nurb(
            1,
            1,
            k1.clone(),
            k1.clone(),
            vec![
                vec![[0.0, 0.0, 0.0], [0.0, s, 0.0]],
                vec![[s, 0.0, 0.0], [s, s, 0.0]],
            ],
        );
        let b_tiny = make_nurb(
            1,
            1,
            k1.clone(),
            k1.clone(),
            vec![
                vec![[0.0, 0.0, s], [0.0, s, s]],
                vec![[s, 0.0, s], [s, s, s]],
            ],
        );
        let na = SurfaceNet::from_nurb(&a_tiny).unwrap();
        let nb = SurfaceNet::from_nurb(&b_tiny).unwrap();
        let bnd = bezier_distance_upper_bound(&na.pieces[0], &nb.pieces[0]).unwrap();
        assert!(
            bnd >= s,
            "constant-weight bound at s=2^-600 must be >= s ({s:e}), got {bnd:e}"
        );
        assert!(
            certify_nurbs_within_tolerance(&a_tiny, &b_tiny, tol, true).is_none(),
            "A=(su,sv,0) vs B=(su,sv,s) at tol=s/2 must NOT certify"
        );

        // 2. General rational unequal-degree path at `s = 2^-600`.
        let k2 = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let b_rat = make_rat_nurb(
            2,
            2,
            k2.clone(),
            k2,
            vec![
                vec![[0.0, 0.0, s], [0.0, 0.5 * s, s], [0.0, s, s]],
                vec![[0.5 * s, 0.0, s], [0.5 * s, 0.5 * s, s], [0.5 * s, s, s]],
                vec![[s, 0.0, s], [s, 0.5 * s, s], [s, s, s]],
            ],
            vec![
                vec![1.0, 1.5, 1.0],
                vec![1.5, 2.0, 1.5],
                vec![1.0, 1.5, 1.0],
            ],
        );
        let nb_rat = SurfaceNet::from_nurb(&b_rat).unwrap();
        let bnd_rat = bezier_distance_upper_bound(&na.pieces[0], &nb_rat.pieces[0]).unwrap();
        assert!(
            bnd_rat >= s,
            "rational bound at s=2^-600 must be >= s ({s:e}), got {bnd_rat:e}"
        );

        // 3. Unit-tangent sheets offset by `s = 2^-600` (so Newton converges and reaches
        //    `bezier_distance_upper_bound` inside `certify_nurbs_within_tolerance`).
        let a_unit = make_nurb(
            1,
            1,
            k1.clone(),
            k1.clone(),
            vec![
                vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
            ],
        );
        let b_unit = make_nurb(
            1,
            1,
            k1.clone(),
            k1,
            vec![
                vec![[0.0, 0.0, s], [0.0, 1.0, s]],
                vec![[1.0, 0.0, s], [1.0, 1.0, s]],
            ],
        );
        assert!(
            certify_nurbs_within_tolerance(&a_unit, &b_unit, tol, true).is_none(),
            "unit sheets offset by 2^-600 at tol=s/2 must NOT certify"
        );
        let ok_bnd = certify_nurbs_within_tolerance(&a_unit, &b_unit, 2.0 * s, true).unwrap();
        assert!(
            ok_bnd >= s && ok_bnd <= 2.0 * s,
            "unit sheets offset by 2^-600 at tol=2s must certify in [s, 2s], got {ok_bnd:e}"
        );
    }

    /// Doot Round 7d #3: identical degree-`(1, 1)` patches with full-multiplicity interior
    /// jump knot `[0, 0, 1/2, 1/2, 1, 1]` and discontinuous x-values `[0, 1, 10, 11]` MUST
    /// be refused (`None`), never canceling the interface between `x = 1` and `x = 10`.
    #[test]
    fn discontinuous_full_multiplicity_knot_refused() {
        let poles = vec![
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 1.0, 0.0],
            [11.0, 0.0, 0.0],
            [11.0, 1.0, 0.0],
        ];
        let pieces = vec![
            BezCell {
                u0: 0.0,
                u1: 0.5,
                v0: 0.0,
                v1: 1.0,
                du: 1,
                dv: 1,
                c: vec![
                    [0.0, 0.0, 0.0, 1.0],
                    [0.0, 1.0, 0.0, 1.0],
                    [1.0, 0.0, 0.0, 1.0],
                    [1.0, 1.0, 0.0, 1.0],
                ],
                err_xyz: 0.0,
                err_w: 0.0,
            },
            BezCell {
                u0: 0.5,
                u1: 1.0,
                v0: 0.0,
                v1: 1.0,
                du: 1,
                dv: 1,
                c: vec![
                    [10.0, 0.0, 0.0, 1.0],
                    [10.0, 1.0, 0.0, 1.0],
                    [11.0, 0.0, 0.0, 1.0],
                    [11.0, 1.0, 0.0, 1.0],
                ],
                err_xyz: 0.0,
                err_w: 0.0,
            },
        ];
        let u_knots = vec![0.0, 0.0, 0.5, 0.5, 1.0, 1.0];
        let v_knots = vec![0.0, 0.0, 1.0, 1.0];
        let net_a = SurfaceNet::from_cartesian_patch_and_pieces(
            1,
            1,
            4,
            2,
            u_knots.clone(),
            v_knots.clone(),
            poles.clone(),
            None,
            [0.0, 1.0, 0.0, 1.0],
            pieces.clone(),
        )
        .unwrap();
        let net_b = SurfaceNet::from_cartesian_patch_and_pieces(
            1,
            1,
            4,
            2,
            u_knots,
            v_knots,
            poles,
            None,
            [0.0, 1.0, 0.0, 1.0],
            pieces,
        )
        .unwrap();
        assert!(
            certify_bspline_coincidence_exact(&net_a, &net_b).is_none(),
            "discontinuous full-multiplicity knot `[0, 0, 1/2, 1/2, 1, 1]` must be refused"
        );
    }

    /// Doot Round 7d false-negative check: planar `A` vs piecewise-linear `B` sharing XY
    /// with `z = [0, 0, 1]` at breaks `[0, 2^-48, 1]` MUST NOT be erased by the floating
    /// prefilter `fp_map_definitely_not_identical`; `ExactRat` must certify the exact
    /// `[0, 2^-48]` strip!
    #[test]
    fn narrow_2_pow_neg_48_knot_not_erased_by_fp_prefilter() {
        let w = det::powi(2.0, -48);
        let a = make_nurb(
            1,
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
            vec![
                vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
            ],
        );
        let b = make_nurb(
            1,
            1,
            vec![0.0, 0.0, w, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
            vec![
                vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                vec![[w, 0.0, 0.0], [w, 1.0, 0.0]],
                vec![[1.0, 0.0, 1.0], [1.0, 1.0, 1.0]],
            ],
        );
        let na = SurfaceNet::from_nurb(&a).unwrap();
        let nb = SurfaceNet::from_nurb(&b).unwrap();
        let cert = certify_bspline_coincidence_exact(&na, &nb)
            .expect("exact `[0, 2^-48]` coincident strip must NOT be erased by floating prefilter");
        assert_eq!(cert.u_grid.len(), 3);
        assert_eq!(cert.u_grid[1], w);
        assert_eq!(cert.cells[0][0], CellVerdict::Identical);
        assert_eq!(cert.cells[1][0], CellVerdict::GraphPeelApart);
        assert!(cert.fully_resolved());
    }
}
