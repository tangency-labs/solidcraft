//! Sweep surfaces with scaling (trajectory decomposed into linear and curved pieces,
//! cross sections placed along it and skinned with cross-boundary derivatives) and
//! the filling of an n-sided hole with bicubically blended Coons patches.
//!
//! Upstream: `source/SMLib/src/NL_SrfAdv.cpp`, `source/SMLib/inc/NL_SrfAdv.h`.
//!
//! | Rust                                         | Upstream               |
//! |----------------------------------------------|------------------------|
//! | [`create_sweep_scale`], [`SweepScaleOptions`] | `N_CreateSweepScale`   |
//! | [`create_sweep_scale_with_placements`]       | `N_CreateSweepScale` with the fork's `placed` |
//! | [`fill_n_sided_hole`], [`NSidedFill`]        | `N_FillNSidedHole`     |
//!
//! Deviations:
//! - A piece of a sweep without rails along which the profile's first or last control
//!   point stays within `MODEL_TOL` (a horn bend: the profile's end on the arc's centre)
//!   is skinned at the trajectory parameters with C1 derivative constraints. G1
//!   rescaling by that end's chord length would collapse its cross derivatives. Every
//!   other piece is skinned as upstream.
//! - Without `curZ` or an up direction, upstream takes the frame's rate at a piece's end
//!   sections from a finite difference of the neighbouring z samples. Where a neighbour
//!   lies past the piece's parameter range, on the next piece, the rate is instead the
//!   projection normal method's own, `z' = -(z . x') x` from the piece's trajectory
//!   derivatives ([`ZSource::RotationMinimizing`], #16959): along an arc whose z turns
//!   (its plane is not square to z) next to a long line, the difference across the joint
//!   is a fraction of the rate, the cross derivatives of the arc's skin miss the frame's
//!   turn, and the inner rows of its net run backwards there. A difference within the
//!   piece is upstream's, and so is one of a closed trajectory whose z vectors were
//!   corrected to close: they also turn by the spread closing gap, which the method's
//!   rate omits.
//! - Not upstream (#18117): a closed trajectory's z vectors are corrected to close by
//!   spreading the closing angle evenly along it ([`create_b_vectors_closing`]), not by
//!   upstream's backward averages, which put the whole turn into the last few samples, and
//!   the end sections of such a closed chain take their rate from the samples on both
//!   sides of the closure, one central difference for both. Upstream's one-sided ends
//!   and crowded turn left the swept surface creased across its closure (its normal
//!   turning by about a degree there along a line swept round a closed 3D spline), so its
//!   offsets did not meet there.
//! - Not upstream: a short interior linear piece whose chord tangent is tilted by endpoint
//!   rounding relative to its longer neighbours' nearly matching tangents (lateral offset
//!   within the sweep tolerance, while the profile's reach times the kink threatens to fold
//!   the net) blends its sweep frame tangent smoothly between the two neighbours' tangents
//!   across the piece instead of jumping onto the tilted chord. This keeps the boundary
//!   sections identical on both sides of each joint so `join` does not average mismatched
//!   rows across a short bridge and fold the control net back on itself.
//! - Out-params become return values (the swept surface; the patches with the center
//!   point and normal); the `NL_STACKS` arguments have no counterpart. The optional
//!   arguments of `N_CreateSweepScale` (`curZ`, `curS`, `tflg`, `tc`, `deg`, `dir`,
//!   `E`) are the fields of [`SweepScaleOptions`]; `N_FillNSidedHole`'s `CI`, `NI`,
//!   `flg` become an `Option<(center, normal)>`.
//! - `N_FillNSidedHole` modifies its inputs in place (2D boundary curves made 3D,
//!   boundary curves and given derivatives made compatible); `cur` and `der` are
//!   `&mut` and modified the same way. `der = NULL` is `None`, `der[i] = NULL` a
//!   `None` entry.
//! - Errors are [`SolidError::Failed`] values (a [`NurbsFailure`] reason) with the upstream `NL_*_ERR` number.
//! - `N_CreateSweepScale` ignores the status of `ST_GetRotationRateOfChange`; it can
//!   only fail where upstream's inputs make it unreachable (a `curZ` that cannot be
//!   differentiated where it was just evaluated, or a single frame sample of a closed
//!   trajectory's corrected z vectors), and the Rust function returns that error. `N_FillNSidedHole` ignores the status of
//!   `N_CrvRefine` on the computed derivative curve, as does the Rust function (the
//!   curve stays unrefined; the refinement fails before modifying it).
//! - Every array access is bounds checked; where upstream would index outside its
//!   arrays (`k` beyond the given derivative curves, a frame parameter past the
//!   sampled ones, a polyline without segments) the functions return
//!   [`SolidError::InvalidInput`].
//! - Not upstream (the SolidCraft fork's upright sweep): `N_CreateSweepScale` takes an up
//!   direction ([`SweepScaleOptions::up`]): z is the up direction made square to the
//!   tangent at every section, the section is turned by the inverse start frame first, and
//!   a trajectory whose tangent comes within [`MIN_UP_ACROSS`] (the sine) of the up
//!   direction is refused (`Unsupported`): there is no upright there.
//! - `N_CreateSweepScale`: a trajectory, cross section or sweep degree above `32767`
//!   (upstream's `NL_DEGREE` is a `short`, so it cannot be expressed there) is
//!   `InvalidInput`.

use crate::error::{nurbs::NurbsFailure, Result, SolidError};
use crate::math::Vec3;
use crate::nurbs::basis_basic::{compatible_knot_array, PTOL};
use crate::nurbs::crv_basic::{curves_are_compatible, Boundary, Curve};
use crate::nurbs::crv_fit::p1::{DataDir, ParamMethod};
use crate::nurbs::crv_geom::ToleranceKind;
use crate::nurbs::crv_nurb::LinearSeg;
use crate::nurbs::crv_tool::p2::make_compatible_adj_knots;
use crate::nurbs::funcs_basic::CurveFunction;
use crate::nurbs::geom::{
    dist_cpolygon, dist_cpt_cpt, normalize, project_pt_plane, pt_along_vector,
    transform_matrix_from_axes, Frame, Plane,
};
use crate::nurbs::index::{at, oob, put};
use crate::nurbs::knots::Side;
use crate::nurbs::math::{combine2_pts, solve_quadratic, CPoint, QuadraticRoots, MODEL_TOL};
use crate::nurbs::srf_basic::{Direction, Surface};
use crate::nurbs::srf_fit::interp_params;
use crate::nurbs::srf_tool::p1::insert_knots;
use crate::nurbs::srf_tool::p2::elevate_degree as srf_elevate_degree;
use crate::nurbs::srf_tool::p3::join;

use super::p1::cross_boundary_derivs_vector_field;
use super::p4::{
    approx_cross_boundary_derivs, create_b_vectors_closing, create_b_vectors_closing_with,
    create_coons_boundary_crvs, create_cross_boundary_deriv_crv, homogeneous_params,
    rotation_rate_of_change, skin_sample_grid, sweep_cross_tangent_crv, CoonsBoundary, Mat3,
    ZSource,
};
use super::p5::{skin_sweep_stations, BoundaryContinuity, SkinBoundaryOptions};

const OP_SWEEP: &str = "nurbs::srf_adv::p6::create_sweep_scale";
const OP_FILL: &str = "nurbs::srf_adv::p6::fill_n_sided_hole";

/// Upstream `MAXPTS` of `N_CreateSweepScale`: the most polyline segments per
/// trajectory piece.
const MAXPTS: usize = 1000;
/// Largest chord-length ratio allowed between adjacent intervals on a curved sweep piece
/// before the longer interval is subdivided. Normal binary Bezier subdivision transitions
/// stay around 2:1; larger jumps (such as a nearly straight stretch left between tight bends)
/// cause C2 cubic skinning to bow far off the trajectory (tangency-labs/solidcraft#36175).
const MAX_CHORD_RATIO: f64 = 3.0;
/// Maximum grading passes for [`grade_curved_params`].
const MAX_GRADE_PASSES: usize = 20;
/// Station cap for [`grade_curved_params`].
const MAX_GRADED_PTS: usize = MAXPTS * 2;

/// Subdivides overly long intervals in a curved trajectory piece's sample parameters so
/// neighbouring chord lengths stay graded before C2 cubic skinning.
fn grade_curved_params(seg: &Curve, mut pars: Vec<f64>, tol: f64) -> Result<Vec<f64>> {
    if pars.len() < 3 {
        return Ok(pars);
    }
    let min_ref = tol.max(MODEL_TOL) * 10.0;
    for _ in 0..MAX_GRADE_PASSES {
        let mut pts = Vec::new();
        for &t in &pars {
            pts.push(seg.eval(t, Side::Left)?);
        }
        let mut chords = Vec::new();
        for pair in pts.windows(2) {
            if let [a, b] = *pair {
                chords.push((b - a).length());
            }
        }
        let mut next = Vec::new();
        if let Some(&first) = pars.first() {
            next.push(first);
        }
        let mut split_any = false;
        for (idx, (&chord, pair)) in chords.iter().zip(pars.windows(2)).enumerate() {
            let [t0, t1] = *pair else {
                continue;
            };
            let left = idx.checked_sub(1).and_then(|j| chords.get(j).copied());
            let right = chords.get(idx + 1).copied();
            let adj = match (left, right) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (Some(a), None) | (None, Some(a)) => Some(a),
                (None, None) => None,
            };
            if let Some(adj) = adj {
                let limit = MAX_CHORD_RATIO * adj.max(min_ref);
                let remaining = pars.len().saturating_sub(idx + 1);
                if chord > limit && next.len() + 1 + remaining <= MAX_GRADED_PTS {
                    let mid = 0.5 * (t0 + t1);
                    if mid > t0 && mid < t1 {
                        next.push(mid);
                        split_any = true;
                    }
                }
            }
            next.push(t1);
        }
        pars = next;
        if !split_any {
            break;
        }
    }
    Ok(pars)
}
/// Not upstream: the least sine of the angle between an upright sweep's trajectory and its up
/// direction (the controlled sweep's convention, `sweep::stations`' `min_across`).
pub const MIN_UP_ACROSS: f64 = 1e-3;
/// Minimum cosine between adjacent tangents for a short interior linear bridge to be
/// treated as nearly tangent (never a genuine corner).
const MIN_BRIDGE_DOT: f64 = 0.999;

/// Euclidean length of `c`'s control polygon (exact for a line, strictly positive for any
/// non-degenerate curved piece including closed arcs).
fn control_polygon_length(c: &Curve) -> f64 {
    c.cpts()
        .windows(2)
        .map(|w| match w {
            [a, b] => (b.to_euclid() - a.to_euclid()).length(),
            _ => 0.0,
        })
        .sum()
}

/// Largest distance of any Euclidean control point of `cur_c` from the origin.
fn profile_reach(cur_c: &Curve) -> f64 {
    cur_c
        .cpts()
        .iter()
        .map(|cp| cp.to_euclid().length())
        .fold(0.0_f64, f64::max)
}

/// For each trajectory piece, `Some((t_prev, t_next))` when it is a short interior linear
/// bridge whose chord direction is perturbed by endpoint rounding relative to its longer
/// neighbours' tangents enough to fold the swept control net across the piece.
///
/// When two tangent 3D curves (for example two circular arcs in different planes) nearly
/// meet and leave a short straight bridge of length `L`, endpoint rounding `eps` tilts the
/// chord by `ang ~ eps / L`. Placing sections perpendicular to that tilted chord swings a
/// profile of reach `R` axially by `R * ang`; once `R * ang` approaches `L`, both the
/// frame jump at the piece ends and `join`'s boundary-row averaging fold the control net
/// back on itself (`SmBSplineSurface` test #5), even though the bridge stays within `tol`
/// of the neighbours' common tangent. Blending the frame tangent smoothly from `t_prev` to
/// `t_next` across the bridge keeps the boundary sections identical on both sides of each
/// joint and keeps every control column monotone, while leaving curved pieces (including
/// genuine tight bends) and normal-length segments untouched.
fn short_linear_bridges(
    segs: &[Curve],
    seg_pbnds: &[LinearSeg],
    cur_c: &Curve,
    tol: f64,
) -> Result<Vec<Option<(Vec3, Vec3)>>> {
    let mut bridges = vec![None; segs.len()];
    if segs.len() < 3 {
        return Ok(bridges);
    }
    let reach = profile_reach(cur_c);
    if !reach.is_finite() || reach <= 0.0 {
        return Ok(bridges);
    }
    let lengths: Vec<f64> = segs.iter().map(control_polygon_length).collect();
    let lat_tol = tol.max(MODEL_TOL);
    for ii in 1..segs.len() - 1 {
        let bounds = rf(seg_pbnds, ii, OP_SWEEP)?;
        if !bounds.linear {
            continue;
        }
        let len = at(&lengths, ii, OP_SWEEP)?;
        let prev_len = at(&lengths, ii - 1, OP_SWEEP)?;
        let next_len = at(&lengths, ii + 1, OP_SWEEP)?;
        // Strict local minimum of length: both neighbours are longer (so their tangents
        // are better conditioned), and no two adjacent pieces can both be bridged.
        if !len.is_finite() || len <= 0.0 || prev_len <= len || next_len <= len {
            continue;
        }
        let prev_bounds = rf(seg_pbnds, ii - 1, OP_SWEEP)?;
        let next_bounds = rf(seg_pbnds, ii + 1, OP_SWEEP)?;
        let (_, t_prev) = rf(segs, ii - 1, OP_SWEEP)?.eval_tangent(prev_bounds.end, Side::Left)?;
        let (_, t_l) = rf(segs, ii, OP_SWEEP)?.eval_tangent(bounds.start, Side::Left)?;
        let (_, t_next) =
            rf(segs, ii + 1, OP_SWEEP)?.eval_tangent(next_bounds.start, Side::Left)?;
        if t_prev.dot(t_l) <= MIN_BRIDGE_DOT
            || t_l.dot(t_next) <= MIN_BRIDGE_DOT
            || t_prev.dot(t_next) <= MIN_BRIDGE_DOT
        {
            continue;
        }
        let sin_prev = t_prev.cross(t_l).length();
        let sin_next = t_l.cross(t_next).length();
        let sin_span = t_prev.cross(t_next).length();
        let kink = sin_prev.max(sin_next);
        if reach * kink < 0.05 * len
            || len * kink > lat_tol
            || sin_span >= kink
            || reach * sin_span >= 0.8 * len
        {
            continue;
        }
        if let Some(slot) = bridges.get_mut(ii) {
            *slot = Some((t_prev, t_next));
        }
    }
    Ok(bridges)
}

/// Unit tangent along a bridged linear piece at fraction `u` in `[0, 1]`.
fn bridge_tangent(t_prev: Vec3, t_next: Vec3, u: f64) -> Result<Vec3> {
    if u <= 0.0 {
        return Ok(t_prev);
    }
    if u >= 1.0 {
        return Ok(t_next);
    }
    Ok(normalize(combine2_pts(1.0 - u, t_prev, u, t_next))?.0)
}

/// Rate of change `[x' | y' | z']` of the bridged rotation-minimizing frame across a linear
/// piece of parameter length `span`.
fn bridge_rotation_rate(t_prev: Vec3, t_next: Vec3, span: f64, xl: Vec3, zl: Vec3) -> Mat3 {
    if !span.is_finite() || span <= 0.0 {
        return [[0.0; 3]; 3];
    }
    let raw_dx = (t_next - t_prev) * (1.0 / span);
    let dx = raw_dx - xl * raw_dx.dot(xl);
    let dz = xl * -zl.dot(dx);
    let dy = dz.cross(xl) + zl.cross(dx);
    [[dx.x, dy.x, dz.x], [dx.y, dy.y, dz.y], [dx.z, dy.z, dz.z]]
}

/// Not upstream: the frame's z of an upright sweep at the unit tangent `x`: `up` (unit) made
/// square to `x`, refused where `x` comes within [`MIN_UP_ACROSS`] of it.
fn upright_z(up: Vec3, x: Vec3) -> Result<Vec3> {
    let w = up - x * up.dot(x);
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !(w.length() > MIN_UP_ACROSS) {
        return Err(SolidError::Unsupported {
            operation: OP_SWEEP,
            reason: "a sweep kept upright along a path that runs along the up direction",
        });
    }
    Ok(normalize(w)?.0)
}

/// Not upstream: the axes of the frame `(xl, yl, zl)` after the turn `(x0, y0, z0)^T` (the
/// inverse of the start frame), the columns of `[xl yl zl] [x0 y0 z0]^T`.
fn after_start(xl: Vec3, yl: Vec3, zl: Vec3, f0: (Vec3, Vec3, Vec3)) -> (Vec3, Vec3, Vec3) {
    let (x0, y0, z0) = f0;
    let col = |a: f64, b: f64, c: f64| xl * a + yl * b + zl * c;
    (
        col(x0.x, y0.x, z0.x),
        col(x0.y, y0.y, z0.y),
        col(x0.z, y0.z, z0.z),
    )
}

/// Upstream `lto` of `N_FillNSidedHole`: the relative arc length tolerance.
const LTO: f64 = 0.05;

/// `&v[i]`.
fn rf<'a, T>(v: &'a [T], i: usize, op: &'static str) -> Result<&'a T> {
    v.get(i).ok_or_else(|| oob(op))
}

/// `&mut v[i]`.
fn mt<'a, T>(v: &'a mut [T], i: usize, op: &'static str) -> Result<&'a mut T> {
    v.get_mut(i).ok_or_else(|| oob(op))
}

/// The last knot of `c` (`U[m]`).
fn last_knot(c: &Curve, op: &'static str) -> Result<f64> {
    c.knots().last().copied().ok_or_else(|| oob(op))
}

/// The first knot of `c` (`U[0]`).
fn first_knot(c: &Curve, op: &'static str) -> Result<f64> {
    c.knots().first().copied().ok_or_else(|| oob(op))
}

/// `C'(u)` (`N_CrvDerivs(.., 1, CD)`, `CD[1]`).
fn deriv1(c: &Curve, u: f64, op: &'static str) -> Result<Vec3> {
    let cd = c.derivs(u, Side::Left, 1)?;
    at(&cd, 1, op)
}

// ---- N_CreateSweepScale ------------------------------------------------------------

/// The optional arguments of [`create_sweep_scale`].
#[derive(Debug, Clone, Copy)]
pub struct SweepScaleOptions<'a> {
    /// Curve giving the local z axis at every trajectory parameter (upstream `curZ`);
    /// its parameter range must be the trajectory's. `None`: the z axes come from the
    /// start axis `z0` by the projection normal method.
    pub cur_z: Option<&'a Curve>,
    /// Scaling curve (upstream `curS`): `curS(t)` scales the section in x, y and z;
    /// its parameter range must be the trajectory's. `None`: no scaling.
    pub cur_s: Option<&'a Curve>,
    /// Interpolate the trajectory (upstream `tflg`): when the cross section passes
    /// through the origin at `tc`, the trajectory becomes an isocurve.
    pub tflg: bool,
    /// Parameter of the cross section at the origin (ignored without `tflg`).
    pub tc: f64,
    /// Degree in the sweep direction (at least the trajectory's with `tflg`).
    pub deg: usize,
    /// [`Direction::U`]: sweep in u (the sections are v-curves); anything else sweeps
    /// in v (the sections are u-curves).
    pub dir: Direction,
    /// Sweeping tolerance (upstream `E > 0`).
    pub e: f64,
    /// Not upstream (the SolidCraft fork's upright sweep): keep the sections upright. At
    /// every section z is this direction made square to the trajectory's tangent
    /// ([`ZSource::Up`]), and the cross section is taken as drawn at the trajectory's
    /// start (turned by the inverse of the start frame first), so it stays as drawn there
    /// and turns only about the up direction as the trajectory turns. `None`: upstream's z
    /// (`cur_z`, else the projection normal method).
    pub up: Option<Vec3>,
}

impl Default for SweepScaleOptions<'_> {
    fn default() -> Self {
        Self {
            cur_z: None,
            cur_s: None,
            tflg: false,
            tc: 0.0,
            deg: 3,
            dir: Direction::V,
            e: 1e-3,
            up: None,
        }
    }
}

/// The sub-sampling of a trajectory piece for the frame vectors (upstream `sub`).
fn frame_subsampling(linear: bool, n_pars: usize) -> usize {
    if linear || n_pars > MAXPTS / 2 {
        0
    } else if n_pars > MAXPTS / 5 {
        1
    } else if n_pars > MAXPTS / 10 {
        2
    } else if n_pars > MAXPTS / 20 {
        3
    } else {
        4
    }
}

/// The rotation matrix `[XL | YL | ZL]` (columns) of a sweep frame.
fn frame_matrix(xl: Vec3, yl: Vec3, zl: Vec3) -> Mat3 {
    [[xl.x, yl.x, zl.x], [xl.y, yl.y, zl.y], [xl.z, yl.z, zl.z]]
}

/// Multiplies the homogeneous coordinates of every control point of `c` by `wt`
/// (weight `1` first unless `rat_c`), as upstream adjusts the cross sections to a
/// rational trajectory.
fn weight_section(c: &mut Curve, wt: f64, rat_c: bool) {
    for pw in c.cpts_mut() {
        let [wx, wy, wz, w0] = pw.to_array();
        let w = if rat_c { w0 } else { 1.0 };
        *pw = CPoint::new(wt * wx, wt * wy, wt * wz, wt * w);
    }
}

/// Sweep surface of the cross section `cur_c` along the trajectory `cur_t` with
/// optional scaling (upstream `N_CreateSweepScale`): `S(u, v) = T(v) + M(v) C(u)`.
///
/// The trajectory is split into its linear and curved pieces (a degree-1 trajectory
/// must be a line); each piece (degree elevated to `deg` when interpolating it) is
/// sampled by a polyline within `E / 2` (at most `MAXPTS` segments, the tolerance
/// growing tenfold until then), refined to enough samples for the degree or the
/// scaling curve. At every sample the (scaled) cross section is placed in the frame
/// `x = T'/|T'|`, `z` from `curZ` or the projection normal method from `z0`, `y = z x
/// x`; with `tflg` and a rational trajectory the sections are weighted by its
/// denominator. The sections of each piece are skinned in v with G1 cross-boundary
/// derivative strips from the sweep's exact cross tangents (the trajectory piece as a
/// rail with `tflg`, where a cross section crossing the origin inside its range is
/// split there and the two skins are joined along the trajectory); the pieces are
/// joined in v after matching their u degrees. For [`Direction::U`] the
/// parametrisation is swapped at the end.
///
/// # Errors
///
/// [`NurbsFailure::BentLinearTrajectory`] for a degree-1 trajectory that is not a line; errors of the
/// called routines; `InvalidInput` for the cases listed in the module notes.
pub fn create_sweep_scale(
    cur_t: &Curve,
    cur_c: &Curve,
    z0: Vec3,
    opt: &SweepScaleOptions<'_>,
) -> Result<Surface> {
    sweep_scale(cur_t, cur_c, z0, opt, None, None)
}

/// Where a sweep put its sections, as the fork's #2572 definition of a general-path sweep
/// reads them (not upstream): the trajectory parameters of the placed sections, those of the
/// frame chain (a superset: the sections and the samples between them) and the unit start
/// normal the chain began from. Empty when the sweep took its frames from a curve.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SweepTrace {
    /// The parameters of the sections of each piece of the path (a linear or a curved one),
    /// ascending: each piece is skinned on its own and the skins are joined.
    pub pieces: Vec<Vec<f64>>,
    /// The parameters of the frame chain, ascending, each once.
    pub chain: Vec<f64>,
    /// The unit normal the chain began from.
    pub start_normal: Vec3,
    /// Per piece of a sweep without rails: whether its skin is interpolated at the
    /// trajectory parameters (a piece along which an end of the profile stays put, or
    /// whose net G1 skinning would fold), rather than at the chord-length parameters of
    /// G1 skinning.
    pub path_parameters: Vec<bool>,
}

/// Whether the first or the last control point of the placed sections stays within
/// `MODEL_TOL` along the piece: the chord length G1 skinning rescales by is then no
/// magnitude (`skin_sweep_stations` measures the same polygons).
fn profile_end_is_fixed(sections: &[Curve]) -> Result<bool> {
    let mut first = Vec::new();
    let mut last = Vec::new();
    for section in sections {
        let points = section.cpts();
        first.push(at(points, 0, OP_SWEEP)?);
        last.push(at(points, section.n(), OP_SWEEP)?);
    }
    Ok(dist_cpolygon(&first) <= MODEL_TOL || dist_cpolygon(&last) <= MODEL_TOL)
}

/// The slope, as a multiple of the true one, from which a cubic spline through even stations
/// turns back in its first span: its slope at the next station is off by `-(2 - sqrt(3))` of the
/// excess, and the span's second control point passes the third at `(3 + sqrt(3)) / 2`.
const FOLDING_SLOPE: f64 = 2.366_025_403_784_438_6;

/// Whether the net folds at an end of the piece once G1 skinning rescales the cross derivatives
/// there. `rates` are the sections' derivatives along the path at its start and end. That
/// skinning interpolates at the sections' averaged chord lengths, and scales the derivatives so
/// that those of the profile's own ends run their whole chord length over the unit range. On the
/// inside of a bend a profile's end nearly stands still while the rest of the section moves on,
/// and the scale it gives carries the rest past the next section.
fn rescaled_rates_fold(sections: &[Curve], rates: [&Curve; 2]) -> Result<bool> {
    let params = match skin_sample_grid(sections)? {
        Some(grid) => interp_params(&grid, ParamMethod::ChordLength, DataDir::U)?,
        None => homogeneous_params(sections)?,
    };
    let (Some(&[p0, p1]), Some(&[pm, pn])) = (params.first_chunk(), params.last_chunk()) else {
        return Ok(false);
    };
    let ([a, b, ..], [.., c, d]) = (sections, sections) else {
        return Ok(false);
    };
    let n = a.n();
    let mut lengths = [0.0; 2];
    for (length, column) in lengths.iter_mut().zip([0, n]) {
        let points: Result<Vec<_>> = sections
            .iter()
            .map(|section| at(section.cpts(), column, OP_SWEEP))
            .collect();
        *length = dist_cpolygon(&points?);
    }
    for (rate, near, next, step) in [(rates[0], a, b, p1 - p0), (rates[1], d, c, pn - pm)] {
        let speed = |j| -> Result<f64> { Ok(at(rate.cpts(), j, OP_SWEEP)?.to_euclid().length()) };
        let scales = [lengths[0] / speed(0)?, lengths[1] / speed(n)?];
        for j in 0..=n {
            // the rescaling runs evenly from one end of the profile to the other
            let along = j as f64 / n.max(1) as f64;
            let scale = scales[0] + (scales[1] - scales[0]) * along;
            let chord = dist_cpt_cpt(at(near.cpts(), j, OP_SWEEP)?, at(next.cpts(), j, OP_SWEEP)?);
            if chord > MODEL_TOL && scale * speed(j)? * step > FOLDING_SLOPE * chord {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// [`create_sweep_scale`] that also reports its [`SweepTrace`] (and, as
/// [`create_sweep_scale_with_placements`], the placements when asked). The surface is the
/// same.
///
/// # Errors
///
/// Those of [`create_sweep_scale`].
pub fn create_sweep_scale_traced(
    cur_t: &Curve,
    cur_c: &Curve,
    z0: Vec3,
    opt: &SweepScaleOptions<'_>,
    placed: Option<&mut SweepPlacements>,
) -> Result<(Surface, SweepTrace)> {
    let mut trace = SweepTrace::default();
    let surface = sweep_scale(cur_t, cur_c, z0, opt, placed, Some(&mut trace))?;
    Ok((surface, trace))
}

/// The local systems a sweep placed its cross section on (the SolidCraft fork's
/// `placed` output of `N_CreateSweepScale`, tangency-labs/smlib 5d3939e): the frames
/// `(OL, XL, YL, ZL)` of the first, the middle (of all placed, in order: index
/// `n / 2` of `n`) and the last section.
pub type SweepPlacements = [Frame; 3];

/// [`create_sweep_scale`] that also reports where it placed the cross section
/// ([`SweepPlacements`]; the SolidCraft fork's `placed` output, tangency-labs/smlib
/// 5d3939e, #1450). The surface is the same as [`create_sweep_scale`]'s.
///
/// # Errors
///
/// Those of [`create_sweep_scale`].
pub fn create_sweep_scale_with_placements(
    cur_t: &Curve,
    cur_c: &Curve,
    z0: Vec3,
    opt: &SweepScaleOptions<'_>,
) -> Result<(Surface, SweepPlacements)> {
    let mut placed = [Frame::default(); 3];
    let surface = sweep_scale(cur_t, cur_c, z0, opt, Some(&mut placed), None)?;
    Ok((surface, placed))
}

/// `N_CreateSweepScale` with the fork's optional `placed` output.
fn sweep_scale(
    cur_t: &Curve,
    cur_c: &Curve,
    z0: Vec3,
    opt: &SweepScaleOptions<'_>,
    mut placed: Option<&mut SweepPlacements>,
    mut trace: Option<&mut SweepTrace>,
) -> Result<Surface> {
    const OP: &str = OP_SWEEP;
    let SweepScaleOptions {
        cur_z,
        cur_s,
        tflg,
        tc,
        deg,
        dir,
        e,
        up,
    } = *opt;
    // not upstream: an upright sweep's unit up direction
    let up = match up {
        Some(u) => Some(normalize(u)?.0),
        None => None,
    };

    // Degrees upstream cannot express (`NL_DEGREE` is a `short`).
    super::degree(deg, OP)?;
    super::degree(cur_c.degree(), OP)?;

    // Get local notation.
    let pt = super::degree(cur_t.degree(), OP)?;
    let mut ruled = false;

    // Decompose trajectory into linear and curved pieces.
    let seg_pbnds: Vec<LinearSeg> = if pt == 1 {
        // Error check: curT better be linear.
        if !cur_t.is_line(MODEL_TOL) {
            return Err(SolidError::nurbs(OP, NurbsFailure::BentLinearTrajectory));
        }
        let (start, end) = cur_t.param_bounds();
        match cur_s {
            Some(s) => {
                if s.is_line(MODEL_TOL) && deg == 1 {
                    ruled = true;
                }
            }
            None => ruled = true,
        }
        vec![LinearSeg {
            start,
            end,
            linear: true,
        }]
    } else {
        cur_t.linear_segs(MODEL_TOL)?
    };
    let n_segs = seg_pbnds.len().checked_sub(1).ok_or_else(|| oob(OP))?;

    // Place curT into the segs array.
    let mut segs: Vec<Curve> = if n_segs == 0 {
        vec![cur_t.clone()]
    } else {
        seg_pbnds
            .iter()
            .map(|s| cur_t.extract_seg(s.start, s.end))
            .collect::<Result<_>>()?
    };

    // Degree elevate the trajectory segments when interpolating it.
    if tflg && deg > pt {
        for s in &mut segs {
            *s = s.elevate_degree(deg - pt)?;
        }
    }

    // Trajectory parameters where the sections are placed.
    let tol = 0.5 * e;
    let mut seg_pars: Vec<Vec<f64>> = Vec::with_capacity(segs.len());
    for (ii, seg) in segs.iter().enumerate() {
        let mut d1 = tol;
        let temp = loop {
            let pl = seg.approx_with_polyline(d1, ToleranceKind::Absolute)?;
            if pl.params.len() <= MAXPTS + 1 {
                break pl.params;
            }
            d1 *= 10.0;
        };
        let temp = if rf(&seg_pbnds, ii, OP)?.linear {
            temp
        } else {
            grade_curved_params(seg, temp, tol)?
        };
        let kk = temp.len().checked_sub(1).ok_or_else(|| oob(OP))?;

        let mut jj = deg;
        if let Some(s) = cur_s {
            jj = s.n() + 1;
        }

        if kk >= jj || ruled {
            seg_pars.push(temp);
        } else {
            if kk == 0 {
                return Err(SolidError::InvalidInput {
                    operation: OP,
                    reason: "polyline without segments (upstream divides by zero)",
                });
            }
            let mm = jj - kk;
            let nn = mm / kk + 1;
            let mut sp = Vec::with_capacity(kk * (nn + 1) + 1);
            sp.push(at(&temp, 0, OP)?);
            for j in 1..=kk {
                let t0 = at(&temp, j - 1, OP)?;
                let t1 = at(&temp, j, OP)?;
                let du = (t1 - t0) / (nn as f64 + 1.0);
                for k1 in 1..=nn {
                    sp.push(t0 + k1 as f64 * du);
                }
                sp.push(t1);
            }
            seg_pars.push(sp);
        }
    }

    // Short interior linear bridges whose chord tangent is perturbed by endpoint rounding
    // enough to fold the swept control net blend their frame tangent between their longer
    // neighbours' tangents so boundary sections match on both sides of each joint.
    let bridges = if cur_z.is_none() && up.is_none() && cur_s.is_none() && !tflg {
        short_linear_bridges(&segs, &seg_pbnds, cur_c, e)?
    } else {
        vec![None; segs.len()]
    };
    let any_bridge = bridges.iter().any(Option::is_some);

    // Frame z vectors at (sub-sampled) parameters when curZ is not given.
    let mut tt: Vec<f64> = Vec::new();
    let mut zl_vecs: Vec<Vec3> = Vec::new();
    // (not upstream, #16959) whether a closed trajectory's z vectors were corrected to close
    let mut closing = false;
    if cur_z.is_none() && up.is_none() {
        tt.push(at(rf(&seg_pars, 0, OP)?, 0, OP)?);
        for (ii, sp) in seg_pars.iter().enumerate() {
            let np = sp.len() - 1;
            let sub = frame_subsampling(rf(&seg_pbnds, ii, OP)?.linear, np);
            if sub == 0 {
                for jj in 1..=np {
                    tt.push(at(sp, jj, OP)?);
                }
            } else {
                for jj in 1..=np {
                    let t0 = at(sp, jj - 1, OP)?;
                    let t1 = at(sp, jj, OP)?;
                    let du = (t1 - t0) / (sub as f64 + 1.0);
                    for k1 in 1..=sub {
                        tt.push(t0 + k1 as f64 * du);
                    }
                    tt.push(t1);
                }
            }
        }
        let (vecs, corrected) = if any_bridge {
            let mut piece_idx = 0usize;
            create_b_vectors_closing_with(cur_t, z0, &tt, |par| {
                while piece_idx + 1 < seg_pbnds.len() && rf(&seg_pbnds, piece_idx, OP)?.end <= par {
                    piece_idx += 1;
                }
                if let Some((t_prev, t_next)) = *rf(&bridges, piece_idx, OP)? {
                    let piece = rf(&seg_pbnds, piece_idx, OP)?;
                    let span = piece.end - piece.start;
                    let u = if span > 0.0 {
                        ((par - piece.start) / span).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    bridge_tangent(t_prev, t_next, u)
                } else {
                    Ok(cur_t.eval_tangent(par, Side::Left)?.1)
                }
            })?
        } else {
            create_b_vectors_closing(cur_t, z0, &tt)?
        };
        zl_vecs = vecs;
        closing = corrected;
        if let Some(trace) = trace.as_mut() {
            trace.pieces.clone_from(&seg_pars);
            trace.chain.clone_from(&tt);
            trace.start_normal = normalize(z0)?.0;
        }
    }

    // Handle trajectory interpolation (rail) and split curC if necessary.
    let mut us = 0.0;
    let split;
    let cur_cs0: Curve;
    let mut cur_cs1: Option<Curve> = None;
    if tflg {
        let (a, b) = cur_c.param_bounds();
        us = a;
        let ue = b;
        if tc > us && tc < ue {
            let (c0, c1) = cur_c.split(tc)?;
            cur_cs0 = c0;
            cur_cs1 = Some(c1);
            split = true;
        } else {
            cur_cs0 = cur_c.clone();
            split = false;
        }
    } else {
        cur_cs0 = cur_c.clone();
        split = false;
    }

    // Not upstream (the upright sweep): the start frame, and the section turned by its inverse
    // so it is placed as drawn at the start.
    let start_frame = match up {
        Some(up) => {
            let (_, x0) = cur_t.eval_tangent(cur_t.param_bounds().0, Side::Left)?;
            let z0u = upright_z(up, x0)?;
            Some((x0, z0u.cross(x0), z0u))
        }
        None => None,
    };
    let (cur_cs0, cur_cs1) = match start_frame {
        Some((x0, y0, z0u)) => {
            let world = Frame::new(Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z);
            let back = transform_matrix_from_axes(Frame::new(Vec3::ZERO, x0, y0, z0u), world)?;
            let mut c0 = cur_cs0;
            c0.transform(&back)?;
            let mut c1 = cur_cs1;
            if let Some(c1) = c1.as_mut() {
                c1.transform(&back)?;
            }
            (c0, c1)
        }
        None => (cur_cs0, cur_cs1),
    };

    // Handle rationality correctly if interpolating the trajectory.
    let mut rat_t = false;
    let mut rat_c = false;
    let mut wtfun: Option<CurveFunction> = None;
    if tflg {
        rat_t = cur_t.is_rational();
        if rat_t {
            if cur_t.cpts().iter().all(|pw| pw.w == 1.0) {
                rat_t = false;
            } else {
                rat_c = cur_c.is_rational();
                cur_t.denom_func(&mut wtfun)?;
            }
        }
    }

    let world = Frame::new(Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z);
    let mut k1 = 0usize;
    let mut dscale1 = [Vec3::new(1.0, 1.0, 1.0), Vec3::ZERO];
    let mut dscale2 = [Vec3::new(1.0, 1.0, 1.0), Vec3::ZERO];
    let mut rma1: Mat3 = [[0.0; 3]; 3];
    let mut rma2: Mat3 = [[0.0; 3]; 3];
    let mut drma1: Mat3 = [[0.0; 3]; 3];
    let mut drma2: Mat3 = [[0.0; 3]; 3];
    let cnt = [BoundaryContinuity::G1; 2];
    let bndy = [Boundary::Top, Boundary::Bottom];

    let mut result: Option<Surface> = None;

    // SolidCraft fork (5d3939e): the sections placed so far, and in all (see `placed`).
    let mut placed_at = 0usize;
    let n_placed: usize = seg_pars.iter().map(Vec::len).sum();

    // The big loop over the trajectory segments.
    for (ii, seg) in segs.iter().enumerate() {
        let sp = rf(&seg_pars, ii, OP)?;
        let np = sp.len() - 1;
        let mut sects1: Vec<Curve> = Vec::with_capacity(np + 1);
        let mut sects2: Vec<Curve> = Vec::with_capacity(np + 1);

        // Scale and place the cross sections.
        for (jj, &par) in sp.iter().enumerate() {
            let mut s1 = cur_cs0.clone();
            let mut s2 = cur_cs1.clone();

            if let Some(cs) = cur_s {
                let scale = cs.eval(par, Side::Left)?;
                if jj == 0 {
                    let d = cs.derivs(par, Side::Left, 1)?;
                    dscale1 = [at(&d, 0, OP)?, at(&d, 1, OP)?];
                }
                if jj == np {
                    let d = cs.derivs(par, Side::Left, 1)?;
                    dscale2 = [at(&d, 0, OP)?, at(&d, 1, OP)?];
                }
                s1.scale(Vec3::ZERO, scale);
                if let Some(s2) = s2.as_mut() {
                    s2.scale(Vec3::ZERO, scale);
                }
            }

            let bridge = *rf(&bridges, ii, OP)?;
            let (ol, xl) = if let Some((t_prev, t_next)) = bridge {
                let ol = seg.eval(par, Side::Left)?;
                let piece = rf(&seg_pbnds, ii, OP)?;
                let span = piece.end - piece.start;
                let u = if span > 0.0 {
                    ((par - piece.start) / span).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                (ol, bridge_tangent(t_prev, t_next, u)?)
            } else {
                seg.eval_tangent(par, Side::Left)?
            };

            let zl = if let Some(up) = up {
                upright_z(up, xl)?
            } else if let Some(cz) = cur_z {
                normalize(cz.eval(par, Side::Left)?)?.0
            } else {
                while at(&tt, k1, OP)? < par {
                    k1 += 1;
                }
                at(&zl_vecs, k1, OP)?
            };

            let yl = zl.cross(xl);
            let rma = transform_matrix_from_axes(world, Frame::new(ol, xl, yl, zl))?;

            // SolidCraft fork (5d3939e): the local systems of the first, middle and last
            // sections.
            if let Some(placed) = placed.as_deref_mut() {
                let slots = [0, n_placed / 2, n_placed.saturating_sub(1)];
                // (not upstream: an upright sweep's section was turned by the inverse start
                // frame first, so its placement is the frame after that turn)
                let (px, py, pz) = match start_frame {
                    Some(f0) => after_start(xl, yl, zl, f0),
                    None => (xl, yl, zl),
                };
                for (slot, frame) in slots.iter().zip(placed.iter_mut()) {
                    if placed_at == *slot {
                        *frame = Frame::new(ol, px, py, pz);
                    }
                }
            }
            placed_at += 1;

            if jj == 0 || jj == np {
                // The finite difference's neighbours in the frame chain. (Not upstream,
                // #18117) a chain corrected to close ends on its first sample, so across the
                // closure each end's neighbour is the other end's: both ends take one rate,
                // and the surface meets itself there as smoothly as along it, where upstream
                // differences each end on its own side.
                let wrap = if closing {
                    let last = zl_vecs.len().checked_sub(1).ok_or_else(|| oob(OP))?;
                    let period = at(&tt, last, OP)? - at(&tt, 0, OP)?;
                    Some((last, period))
                } else {
                    None
                };
                let prev = match (k1.checked_sub(1), wrap) {
                    (Some(k0), _) => Some((at(&zl_vecs, k0, OP)?, at(&tt, k0, OP)?)),
                    (None, Some((last, period))) if last > 1 => {
                        Some((at(&zl_vecs, last - 1, OP)?, at(&tt, last - 1, OP)? - period))
                    }
                    (None, _) => None,
                };
                let next = match wrap {
                    _ if k1 + 1 < zl_vecs.len() => {
                        Some((at(&zl_vecs, k1 + 1, OP)?, at(&tt, k1 + 1, OP)?))
                    }
                    Some((last, period)) if last > 1 => {
                        Some((at(&zl_vecs, 1, OP)?, at(&tt, 1, OP)? + period))
                    }
                    _ => None,
                };
                // (not upstream, #16959) a neighbour past this piece's parameter range
                // lies on the next piece, whose frame can turn at another rate: there the
                // rate is the projection normal method's own, unless the chain was
                // corrected to close (it then also turns by the spread gap, which only
                // the difference of the samples sees)
                let piece = rf(&seg_pbnds, ii, OP)?;
                let outside = |n: Option<(Vec3, f64)>| {
                    n.is_some_and(|(_, t)| t < piece.start || t > piece.end)
                };
                let across = !closing && (outside(prev) || outside(next));
                let zsrc = match (up, cur_z) {
                    (Some(up), _) => ZSource::Up(up),
                    (None, Some(cz)) => ZSource::Curve(cz),
                    (None, None) if across => ZSource::RotationMinimizing(zl),
                    (None, None) => ZSource::Samples { z: zl, prev, next },
                };
                let drma = if let Some((t_prev, t_next)) = bridge {
                    bridge_rotation_rate(t_prev, t_next, piece.end - piece.start, xl, zl)
                } else {
                    rotation_rate_of_change(seg, par, zsrc)?
                };
                if jj == 0 {
                    rma1 = frame_matrix(xl, yl, zl);
                    drma1 = drma;
                } else {
                    rma2 = frame_matrix(xl, yl, zl);
                    drma2 = drma;
                }
            }

            s1.transform(&rma)?;
            if let Some(s2) = s2.as_mut() {
                s2.transform(&rma)?;
            }

            if tflg && rat_t {
                let wt = wtfun
                    .as_ref()
                    .ok_or_else(|| oob(OP))?
                    .eval(par, Side::Left)?;
                weight_section(&mut s1, wt, rat_c);
                if let Some(s2) = s2.as_mut() {
                    weight_section(s2, wt, rat_c);
                }
            }

            sects1.push(s1);
            if let Some(s2) = s2 {
                sects2.push(s2);
            }
        }

        // Define the boundary cross derivatives.
        let lseg = rf(&seg_pbnds, ii, OP)?;
        let derivs1 = deriv1(seg, lseg.start, OP)?;
        let derivs2 = deriv1(seg, lseg.end, OP)?;

        let skin = if split {
            let cs1 = cur_cs1.as_ref().ok_or_else(|| oob(OP))?;
            let ct10 =
                sweep_cross_tangent_crv(derivs1, dscale1[0], dscale1[1], &rma1, &drma1, &cur_cs0)?;
            let ct11 =
                sweep_cross_tangent_crv(derivs2, dscale2[0], dscale2[1], &rma2, &drma2, &cur_cs0)?;
            let ct20 =
                sweep_cross_tangent_crv(derivs1, dscale1[0], dscale1[1], &rma1, &drma1, cs1)?;
            let ct21 =
                sweep_cross_tangent_crv(derivs2, dscale2[0], dscale2[1], &rma2, &drma2, cs1)?;
            let ds0 =
                cross_boundary_derivs_vector_field(rf(&sects1, 0, OP)?, &ct10, Boundary::Top)?;
            let de0 =
                cross_boundary_derivs_vector_field(rf(&sects1, np, OP)?, &ct11, Boundary::Bottom)?;
            let ds1 =
                cross_boundary_derivs_vector_field(rf(&sects2, 0, OP)?, &ct20, Boundary::Top)?;
            let de1 =
                cross_boundary_derivs_vector_field(rf(&sects2, np, OP)?, &ct21, Boundary::Bottom)?;

            // Skin from the cross-section start to the trajectory, then from the
            // trajectory to the cross-section end, and join along the trajectory.
            let mut o1 = SkinBoundaryOptions {
                der: Some([Some(ds0), Some(de0)]),
                cmp: true,
                cnt,
                bnd: bndy,
                rail: Some([None, Some(seg.clone())]),
                deg,
                es: 0.0,
                dir: Direction::V,
                ts: Some(sp.clone()),
                kns: None,
                homogeneous_spacing: false,
            };
            let s2 = skin_sweep_stations(&mut sects1, &mut o1)?;
            let mut o2 = SkinBoundaryOptions {
                der: Some([Some(ds1), Some(de1)]),
                cmp: true,
                cnt,
                bnd: bndy,
                rail: Some([Some(seg.clone()), None]),
                deg,
                es: 0.0,
                dir: Direction::V,
                ts: Some(sp.clone()),
                kns: None,
                homogeneous_spacing: false,
            };
            let s3 = skin_sweep_stations(&mut sects2, &mut o2)?;
            join(&s2, &s3, Direction::U, MODEL_TOL)?
        } else {
            let ct10 =
                sweep_cross_tangent_crv(derivs1, dscale1[0], dscale1[1], &rma1, &drma1, &cur_cs0)?;
            let ct11 =
                sweep_cross_tangent_crv(derivs2, dscale2[0], dscale2[1], &rma2, &drma2, &cur_cs0)?;
            let ds0 =
                cross_boundary_derivs_vector_field(rf(&sects1, 0, OP)?, &ct10, Boundary::Top)?;
            let de0 =
                cross_boundary_derivs_vector_field(rf(&sects1, np, OP)?, &ct11, Boundary::Bottom)?;

            // Without rails, G1 skinning rescales the cross derivatives by the chord
            // length of the sections' first and last control points. Where either end
            // stays within MODEL_TOL (the skinner's coincidence tolerance) over the
            // piece, as at a horn bend where the profile's end sits on the arc's
            // centre, that length is no magnitude and the rescaled derivatives collapse.
            // Such a piece keeps the derivatives as computed, in the trajectory
            // parameter, and is interpolated at those same parameters (C1).
            // So does a piece whose net the rescaled derivatives would fold.
            let fixed_end = !tflg
                && !ruled
                && (profile_end_is_fixed(&sects1)?
                    || rescaled_rates_fold(&sects1, [&ct10, &ct11])?);
            if let Some(trace) = trace.as_mut() {
                trace.path_parameters.push(fixed_end);
            }
            let (ts, rail, cnt) = if tflg {
                let r = if tc == us {
                    [Some(seg.clone()), None]
                } else {
                    [None, Some(seg.clone())]
                };
                (Some(sp.clone()), Some(r), cnt)
            } else if fixed_end {
                (Some(sp.clone()), None, [BoundaryContinuity::C1; 2])
            } else {
                (None, None, cnt)
            };
            // If ruled ignore end derivatives.
            let der = if ruled {
                None
            } else {
                Some([Some(ds0), Some(de0)])
            };
            let mut o = SkinBoundaryOptions {
                der,
                cmp: true,
                cnt,
                bnd: bndy,
                rail,
                deg,
                es: e,
                dir: Direction::V,
                ts,
                kns: None,
                homogeneous_spacing: false,
            };
            skin_sweep_stations(&mut sects1, &mut o)?
        };

        // Merge surfaces.
        result = Some(match result {
            None => skin,
            Some(sur1) => {
                let (ps, _) = sur1.degrees();
                let (pt2, _) = skin.degrees();
                let (sur1, sur2) = match ps.cmp(&pt2) {
                    core::cmp::Ordering::Less => {
                        (srf_elevate_degree(&sur1, pt2 - ps, Direction::U)?, skin)
                    }
                    core::cmp::Ordering::Greater => {
                        let s = srf_elevate_degree(&skin, ps - pt2, Direction::U)?;
                        (sur1, s)
                    }
                    core::cmp::Ordering::Equal => (sur1, skin),
                };
                join(&sur1, &sur2, Direction::V, MODEL_TOL)?
            }
        });
    }

    let mut sur = result.ok_or_else(|| oob(OP))?;

    // Make sure the sweep direction is correct.
    if dir == Direction::U {
        sur.swap_uv();
    }
    Ok(sur)
}

// ---- N_FillNSidedHole --------------------------------------------------------------

/// The result of [`fill_n_sided_hole`].
#[derive(Debug, Clone, PartialEq)]
pub struct NSidedFill {
    /// The `k + 1` patches; patch `i` fills the corner between the second half of
    /// boundary `i - 1` and the first half of boundary `i`.
    pub surfaces: Vec<Surface>,
    /// The center point (upstream `CI` on output).
    pub center: Vec3,
    /// The unit center normal (upstream `NI` on output).
    pub normal: Vec3,
}

/// `(i - 1) mod (k + 1)`.
fn prev(i: usize, k: usize) -> usize {
    if i == 0 {
        k
    } else {
        i - 1
    }
}

/// `(i + 1) mod (k + 1)`.
fn next(i: usize, k: usize) -> usize {
    if i == k {
        0
    } else {
        i + 1
    }
}

/// The curves of the corner patch layout, by upstream name.
struct Net {
    cur_l: Vec<Curve>,
    cur_r: Vec<Curve>,
    der_l: Vec<Curve>,
    der_r: Vec<Curve>,
    cur_i: Vec<Curve>,
    bdr_l: Vec<Curve>,
    bdr_r: Vec<Curve>,
}

impl Net {
    /// Makes the seven curves meeting along inner curve `i` compatible unless they
    /// are (`N_CrvsAreCombatible` / `N_CrvsMakeCompatibleAdjKnots`), in place.
    fn make_compatible(&mut self, i: usize, k: usize) -> Result<()> {
        const OP: &str = OP_FILL;
        let a = prev(i, k);
        let b = next(i, k);
        let mut cc = vec![
            rf(&self.cur_r, a, OP)?.clone(),
            rf(&self.cur_i, i, OP)?.clone(),
            rf(&self.cur_l, b, OP)?.clone(),
            rf(&self.der_r, a, OP)?.clone(),
            rf(&self.bdr_l, i, OP)?.clone(),
            rf(&self.bdr_r, i, OP)?.clone(),
            rf(&self.der_l, b, OP)?.clone(),
        ];
        if curves_are_compatible(&cc) {
            return Ok(());
        }
        let res = make_compatible_adj_knots(&mut cc, PTOL);
        let mut it = cc.into_iter();
        let mut store = |v: &mut Vec<Curve>, j: usize| -> Result<()> {
            if let Some(c) = it.next() {
                put(v, j, c, OP)?;
            }
            Ok(())
        };
        store(&mut self.cur_r, a)?;
        store(&mut self.cur_i, i)?;
        store(&mut self.cur_l, b)?;
        store(&mut self.der_r, a)?;
        store(&mut self.bdr_l, i)?;
        store(&mut self.bdr_r, i)?;
        store(&mut self.der_l, b)?;
        res
    }
}

/// The end factors `|C1'| / |D(t0)|` and `|C2'| / |D(t1)|` rescaling the derivative
/// curve `d` to the end tangents of `c1` and `c2` (at the given parameters).
fn end_factors(
    d: &Curve,
    t0: f64,
    t1: f64,
    c1: (&Curve, f64),
    c2: (&Curve, f64),
) -> Result<[f64; 2]> {
    let dlv = d.eval(t0, Side::Left)?;
    let drv = d.eval(t1, Side::Left)?;
    let cd1 = deriv1(c1.0, c1.1, OP_FILL)?;
    let cd2 = deriv1(c2.0, c2.1, OP_FILL)?;
    let dl = dlv.length();
    let dr = drv.length();
    let alf = cd1.length();
    let bet = cd2.length();
    Ok([alf / dl, bet / dr])
}

/// Rescales `c` by the linear function with end values `fu` (the shared `cfn`, whose
/// knots the product may rescale in place, as upstream).
fn rescale(cfn: &mut CurveFunction, fu: [f64; 2], c: &mut Curve) -> Result<Curve> {
    let v = cfn.values_mut();
    put(v, 0, fu[0], OP_FILL)?;
    put(v, 1, fu[1], OP_FILL)?;
    cfn.multiply_crv(c)
}

/// The derivative across boundary `i` when none is given: the line between the
/// neighbours' end tangents, elevated to the boundary's degree and refined with its
/// interior knots (when it has at least two).
fn computed_derivative(
    cur: &[Curve],
    cur_l: &[Curve],
    cur_r: &[Curve],
    i: usize,
    k: usize,
) -> Result<Curve> {
    const OP: &str = OP_FILL;
    let a = prev(i, k);
    let b = next(i, k);
    let ra = rf(cur_r, a, OP)?;
    let lb = rf(cur_l, b, OP)?;
    let cd1 = deriv1(ra, first_knot(ra, OP)?, OP)?;
    let cd2 = deriv1(lb, first_knot(lb, OP)?, OP)?;
    let mut der_a = Curve::new(
        vec![CPoint::from_point(cd1), CPoint::from_point(cd2)],
        1,
        vec![0.0, 0.0, 1.0, 1.0],
    )?;
    let ci = rf(cur, i, OP)?;
    let p = ci.degree();
    let n = ci.n();
    let u = ci.knots();
    if p > 1 {
        der_a = der_a.elevate_degree(p - 1)?;
    }
    // mx = n - p - 1 > 0
    if n > p + 1 {
        let mx = n - p - 1;
        let ux = u.get(p + 1..=p + 1 + mx).ok_or_else(|| oob(OP))?;
        // Upstream ignores a failure (the curve is then unchanged).
        if let Ok(r) = der_a.refine(ux) {
            der_a = r;
        }
    }
    Ok(der_a)
}

/// WR-461 (#1170): shortens the cross-boundary derivative `top_deriv` across the
/// inner curve `top` where the bicubic blend from `bottom` would leave the tangent
/// plane of `bottom` (spanned by its tangent and `bottom_deriv`) to the side away from
/// `top`. Along `v` the blend's height above that plane is a cubic Bezier with control
/// heights `0, 0, D - dv m / 3, D` (`D` the height of `top`, `m` the derivative's
/// normal component, `dv` the parameter length); with all four on `top`'s side the
/// curve is too, so a control height on the other side is what has to be removed. At
/// every inner control point of `top` where that happens the factor that brings it to
/// zero is found, and the smallest factor scales the derivative's control points
/// `2..=n-3` together: a single factor keeps the direction, so G1 across `top`, and the
/// four end control points (the corner values and the twists that the neighbouring
/// curves share) are untouched. The condition is sufficient, not necessary: it also
/// acts, slightly, where the blend dips below the plane by less than the neighbour's
/// own curvature leaves room for (a round's surface lies below its tangent plane).
/// A quadrilateral whose curves are not compatible (one control point per index) or
/// whose parameter length is not positive is left alone. The plane is the tangent
/// plane at the Greville points, so "inside the neighbour" is exact for a planar
/// neighbour only.
fn limit_cross_deriv(
    bottom: &Curve,
    bottom_deriv: &Curve,
    top: &Curve,
    top_deriv: &mut Curve,
    dv: f64,
) -> Result<()> {
    const OP: &str = OP_FILL;
    let n = top.cpts().len();
    let p = top.degree();
    if bottom.cpts().len() != n
        || bottom_deriv.cpts().len() != n
        || top_deriv.cpts().len() != n
        || dv <= 0.0
    {
        return Ok(());
    }
    let knots = top.knots().to_vec();
    let mut scale = 1.0_f64;
    // the factor is found at every inner control point, but applied only to 2..=n-3:
    // control points 0, 1, n-2 and n-1 are the corner values and twists that the
    // neighbouring curves share
    for j in 1..n.saturating_sub(1) {
        // Greville abscissa of control point j.
        let xi = match knots.get(j + 1..j + 1 + p) {
            Some(s) if p > 0 => s.iter().sum::<f64>() / p as f64,
            _ => continue,
        };
        let b = bottom.eval(xi, Side::Left)?;
        let t = top.eval(xi, Side::Left)?;
        let normal = deriv1(bottom, xi, OP)?.cross(bottom_deriv.eval(xi, Side::Left)?);
        let l = normal.length();
        if l <= 0.0 {
            continue;
        }
        let normal = normal / l;
        let height = (t - b).dot(normal);
        let cp = at(top_deriv.cpts(), j, OP)?;
        let m = Vec3::new(cp.x, cp.y, cp.z).dot(normal);
        // `height` and `m` are nonzero here: `inner` is on the other side of zero.
        if height * (height - dv / 3.0 * m) < 0.0 {
            scale = scale.min(3.0 * height / (dv * m));
        }
    }
    if scale < 1.0 {
        for c in top_deriv
            .cpts_mut()
            .iter_mut()
            .take(n.saturating_sub(2))
            .skip(2)
        {
            c.x *= scale;
            c.y *= scale;
            c.z *= scale;
        }
    }
    Ok(())
}

/// [`limit_cross_deriv`] on both inner-curve derivatives of every quadrilateral.
fn limit_inner_cross_derivs(net: &mut Net, k: usize) -> Result<()> {
    const OP: &str = OP_FILL;
    for i in 0..=k {
        let a = prev(i, k);
        let (u0, ur) = rf(&net.cur_l, i, OP)?.param_bounds();
        let (v0, vs) = rf(&net.cur_r, a, OP)?.param_bounds();
        let (du, dv) = (ur - u0, vs - v0);
        let (bottom, bottom_deriv, top) = (
            rf(&net.cur_l, i, OP)?.clone(),
            rf(&net.der_l, i, OP)?.clone(),
            rf(&net.cur_i, a, OP)?.clone(),
        );
        limit_cross_deriv(&bottom, &bottom_deriv, &top, mt(&mut net.bdr_l, a, OP)?, dv)?;
        let (left, left_deriv, right) = (
            rf(&net.cur_r, a, OP)?.clone(),
            rf(&net.der_r, a, OP)?.clone(),
            rf(&net.cur_i, i, OP)?.clone(),
        );
        limit_cross_deriv(&left, &left_deriv, &right, mt(&mut net.bdr_r, i, OP)?, du)?;
    }
    Ok(())
}

/// Fills an n-sided hole with `k + 1` patches (upstream `N_FillNSidedHole`).
///
/// Given `k + 1 >= 3` non-rational boundary curves `cur` (the end of `cur[i]` is the
/// start of `cur[i+1]`) and optional non-rational cross-boundary derivatives `der`
/// (`None`, or an entry per curve, `None` where it is computed by blending the
/// neighbours' end tangents), the boundaries and derivatives are split at their
/// midpoints; inner cubic curves run from each midpoint to a center point where they
/// share the tangent plane with normal `NI` (both given in `center`, or computed from
/// the midpoints and the scaled middle derivatives). Cross-boundary derivatives across
/// the inner curves are built, magnitudes adjusted, twist compatibility enforced by
/// approximating the derivatives within `eps` degrees, and a bicubically blended
/// Coons patch is fitted into each quadrilateral; knots are finally merged along the
/// common boundaries.
///
/// # Errors
///
/// [`NurbsFailure::Input`] for fewer than three curves, rational input, or boundaries
/// that do not join (by more than `NL_MTOL`); [`NurbsFailure::Geometry`] when an inner
/// curve's quadratic has fewer than two roots; errors of the called routines;
/// `InvalidInput` for a `der` with fewer entries than `cur` and the cases listed in
/// the module notes.
pub fn fill_n_sided_hole(
    cur: &mut [Curve],
    mut der: Option<&mut [Option<Curve>]>,
    eps: f64,
    center: Option<(Vec3, Vec3)>,
) -> Result<NSidedFill> {
    const OP: &str = OP_FILL;

    // Check input.
    if cur.len() < 3 {
        return Err(SolidError::nurbs(OP, NurbsFailure::Input));
    }
    let k = cur.len() - 1;
    if let Some(d) = der.as_deref() {
        if d.len() < cur.len() {
            return Err(oob(OP));
        }
    }
    let der_at = |der: &Option<&mut [Option<Curve>]>, i: usize| -> Option<Curve> {
        der.as_deref()
            .and_then(|d| d.get(i))
            .and_then(Option::as_ref)
            .cloned()
    };

    for i in 0..=k {
        let c = mt(cur, i, OP)?;
        if c.is_rational() {
            return Err(SolidError::nurbs(OP, NurbsFailure::Input));
        }
        if !c.is_3d() {
            c.to_3d();
        }
        if let Some(d) = der_at(&der, i) {
            if d.is_rational() {
                return Err(SolidError::nurbs(OP, NurbsFailure::Input));
            }
        }
    }

    // Check compatibility.
    for i in 0..=k {
        if let Some(d) = der_at(&der, i) {
            let mut cc = vec![rf(cur, i, OP)?.clone(), d];
            if !curves_are_compatible(&cc) {
                let res = make_compatible_adj_knots(&mut cc, PTOL);
                let mut it = cc.into_iter();
                if let Some(c) = it.next() {
                    put(cur, i, c, OP)?;
                }
                if let (Some(c), Some(ds)) = (it.next(), der.as_deref_mut()) {
                    put(ds, i, Some(c), OP)?;
                }
                res?;
            }
        }
    }

    // Check direction of parametrization.
    for i in 0..=k {
        let b = next(i, k);
        let ci = rf(cur, i, OP)?;
        let cb = rf(cur, b, OP)?;
        let ml = ci.eval(last_knot(ci, OP)?, Side::Left)?;
        let mr = cb.eval(first_knot(cb, OP)?, Side::Left)?;
        let a = ml - mr;
        if a.length() > MODEL_TOL {
            return Err(SolidError::nurbs(OP, NurbsFailure::Input));
        }
    }

    // Split boundary curves at their mid points.
    let mut cur_l: Vec<Curve> = Vec::with_capacity(k + 1);
    let mut cur_r: Vec<Curve> = Vec::with_capacity(k + 1);
    let mut mpt: Vec<Vec3> = Vec::with_capacity(k + 1);
    let mut ph = 0;
    for c in cur.iter() {
        let p = c.degree();
        if p > ph {
            ph = p;
        }
        let um = 0.5 * (first_knot(c, OP)? + last_knot(c, OP)?);
        mpt.push(c.eval(um, Side::Left)?);
        let (l, mut r) = c.split(um)?;
        r.reverse()?;
        cur_l.push(l);
        cur_r.push(r);
    }

    // Check degrees.
    ph = ph.max(3);
    for i in 0..=k {
        let l = mt(&mut cur_l, i, OP)?;
        let pl = l.degree();
        if pl < ph {
            *l = l.elevate_degree(ph - pl)?;
        }
        let r = mt(&mut cur_r, i, OP)?;
        let pr = r.degree();
        if pr < ph {
            *r = r.elevate_degree(ph - pr)?;
        }
    }

    // Split derivative curves at their mid points.
    let mut der_l: Vec<Curve> = Vec::with_capacity(k + 1);
    let mut der_r: Vec<Curve> = Vec::with_capacity(k + 1);
    let mut dmid: Vec<Vec3> = Vec::with_capacity(k + 1);
    for i in 0..=k {
        let dc = if let Some(d) = der_at(&der, i) {
            // Derivative passed in.
            d
        } else {
            // Compute derivative.
            computed_derivative(cur, &cur_l, &cur_r, i, k)?
        };
        // Get mid derivative.
        let um = 0.5 * (first_knot(&dc, OP)? + last_knot(&dc, OP)?);
        dmid.push(dc.eval(um, Side::Left)?);
        // Split derivative curve.
        let (l, mut r) = dc.split(um)?;
        r.reverse()?;
        der_l.push(l);
        der_r.push(r);
    }

    for i in 0..=k {
        // Check degrees.
        let l = mt(&mut der_l, i, OP)?;
        let pl = l.degree();
        if pl < ph {
            *l = l.elevate_degree(ph - pl)?;
        }
        let r = mt(&mut der_r, i, OP)?;
        let pr = r.degree();
        if pr < ph {
            *r = r.elevate_degree(ph - pr)?;
        }

        // Check direction of derivatives.
        let a = prev(i, k);
        let b = next(i, k);
        let ra = rf(&cur_r, a, OP)?;
        let lb = rf(&cur_l, b, OP)?;
        let cd1 = deriv1(ra, first_knot(ra, OP)?, OP)?;
        let cd2 = deriv1(lb, first_knot(lb, OP)?, OP)?;

        let dli = rf(&der_l, i, OP)?;
        let dri = rf(&der_r, i, OP)?;
        let dl_pt = dli.eval(first_knot(dli, OP)?, Side::Left)?;
        let dr_pt = dri.eval(first_knot(dri, OP)?, Side::Left)?;

        let dl = cd1.dot(dl_pt);
        let dr = cd2.dot(dr_pt);

        if dl < 0.0 {
            for pw in mt(&mut der_l, i, OP)?.cpts_mut() {
                *pw = pw.scale(-1.0);
            }
        }
        if dr < 0.0 {
            for pw in mt(&mut der_r, i, OP)?.cpts_mut() {
                *pw = pw.scale(-1.0);
            }
        }
        if dl < 0.0 && dr < 0.0 {
            let d = mt(&mut dmid, i, OP)?;
            *d = -*d;
        }
    }

    // Scale magnitude of middle derivative.
    for i in 0..=k {
        let a = prev(i, k);
        let b = next(i, k);
        let ca = rf(cur, a, OP)?;
        let cb = rf(cur, b, OP)?;
        let dl = ca.arc_length(
            first_knot(ca, OP)?,
            last_knot(ca, OP)?,
            LTO,
            ToleranceKind::Relative,
        )?;
        let dr = cb.arc_length(
            first_knot(cb, OP)?,
            last_knot(cb, OP)?,
            LTO,
            ToleranceKind::Relative,
        )?;
        let d = mt(&mut dmid, i, OP)?;
        let mag = d.length();
        let la = 0.25 * (dl + dr);
        let fac = la / mag;
        *d *= fac;
    }

    // Get center point and normal vector.
    let (cc, nn0) = match center {
        None => {
            let q: Vec<Vec3> = mpt
                .iter()
                .zip(&dmid)
                .map(|(&m, &d)| pt_along_vector(m, 0.5, d))
                .collect();
            let mut cc = Vec3::ZERO;
            for &qi in &q {
                cc += qi;
            }
            let fac = 1.0 / (k as f64 + 1.0);
            cc *= fac;

            let mut nn = Vec3::ZERO;
            for i in 0..=k {
                let b = next(i, k);
                let a = at(&mpt, i, OP)? - cc;
                let bb = at(&mpt, b, OP)? - cc;
                let f = a.cross(bb);
                nn += f;
            }
            let fac = 1.0 / (k as f64 + 1.0);
            nn *= fac;
            (cc, nn)
        }
        Some((c, n)) => (c, n),
    };
    let (nn, _) = normalize(nn0)?;
    let pln = Plane::new(cc, nn);

    // Get inner boundary curves.
    let mut cur_i: Vec<Curve> = Vec::with_capacity(k + 1);
    for i in 0..=k {
        let mi = at(&mpt, i, OP)?;
        let (t0, _) = normalize(at(&dmid, i, OP)?)?;
        let a = project_pt_plane(pln, mi)?;
        let (t3, _) = normalize(cc - a)?;

        let a = t0 + t3;
        let b = cc - mi;
        let mag = a.length();
        let del = b.length();
        let dl = a.dot(b);

        let alf = 16.0 - mag * mag;
        let bet = 12.0 * dl;
        let gam = -36.0 * del * del;

        let fac = match solve_quadratic(alf, bet, gam)? {
            QuadraticRoots::Two(_, r2) => r2,
            QuadraticRoots::None | QuadraticRoots::One(_) => {
                return Err(SolidError::nurbs(OP, NurbsFailure::Geometry));
            }
        };
        let fac = fac / 3.0;

        let a = pt_along_vector(mi, fac, t0);
        let b = pt_along_vector(cc, -fac, t3);

        cur_i.push(Curve::new(
            vec![
                CPoint::from_point(mi),
                CPoint::from_point(a),
                CPoint::from_point(b),
                CPoint::from_point(cc),
            ],
            3,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        )?);
    }

    // Get unit normals at the mid points.
    let mut nrm: Vec<Vec3> = Vec::with_capacity(k + 1);
    for i in 0..=k {
        let li = rf(&cur_l, i, OP)?;
        let ii = rf(&cur_i, i, OP)?;
        let cd1 = deriv1(li, last_knot(li, OP)?, OP)?;
        let cd2 = deriv1(ii, first_knot(ii, OP)?, OP)?;
        let (n, _) = normalize(cd1.cross(cd2))?;
        nrm.push(n);
    }

    // Get cross-boundary derivatives across the inner curves.
    let mut bdr_l: Vec<Curve> = Vec::with_capacity(k + 1);
    let mut bdr_r: Vec<Curve> = Vec::with_capacity(k + 1);
    for i in 0..=k {
        let a = prev(i, k);
        let b = next(i, k);
        let ri = rf(&cur_r, i, OP)?;
        let ib = rf(&cur_i, b, OP)?;
        let cd1 = deriv1(ri, last_knot(ri, OP)?, OP)?;
        let cd2 = deriv1(ib, last_knot(ib, OP)?, OP)?;
        let ii = rf(&cur_i, i, OP)?;
        let ni = at(&nrm, i, OP)?;
        bdr_l.push(create_cross_boundary_deriv_crv(ii, ni, nn, cd1, cd2)?);

        let li = rf(&cur_l, i, OP)?;
        let ia = rf(&cur_i, a, OP)?;
        let cd1 = deriv1(li, last_knot(li, OP)?, OP)?;
        let cd2 = deriv1(ia, last_knot(ia, OP)?, OP)?;
        bdr_r.push(create_cross_boundary_deriv_crv(ii, ni, nn, cd1, cd2)?);
    }

    let mut net = Net {
        cur_l,
        cur_r,
        der_l,
        der_r,
        cur_i,
        bdr_l,
        bdr_r,
    };

    // Make boundary and cross-derivatives compatible.
    for i in 0..=k {
        net.make_compatible(i, k)?;
    }

    // Adjust derivative magnitudes.
    let mut cfn = CurveFunction::new(vec![0.0, 0.0], 1, vec![0.0, 0.0, 1.0, 1.0])?;
    for i in 0..=k {
        let a = prev(i, k);
        let u = rf(&net.cur_l, i, OP)?.knots().to_vec();
        let v = rf(&net.cur_r, a, OP)?.knots().to_vec();
        let (u0, ur) = (at(&u, 0, OP)?, *u.last().ok_or_else(|| oob(OP))?);
        let (v0, vs) = (at(&v, 0, OP)?, *v.last().ok_or_else(|| oob(OP))?);

        let fu = end_factors(
            rf(&net.der_r, a, OP)?,
            v0,
            vs,
            (rf(&net.cur_l, i, OP)?, u0),
            (rf(&net.cur_i, a, OP)?, u0),
        )?;
        let slot = mt(&mut net.der_r, a, OP)?;
        *slot = rescale(&mut cfn, fu, slot)?;

        let fu = end_factors(
            rf(&net.der_l, i, OP)?,
            u0,
            ur,
            (rf(&net.cur_r, a, OP)?, v0),
            (rf(&net.cur_i, i, OP)?, v0),
        )?;
        let slot = mt(&mut net.der_l, i, OP)?;
        *slot = rescale(&mut cfn, fu, slot)?;

        let fu = end_factors(
            rf(&net.bdr_r, i, OP)?,
            v0,
            vs,
            (rf(&net.cur_l, i, OP)?, ur),
            (rf(&net.cur_i, a, OP)?, ur),
        )?;
        let slot = mt(&mut net.bdr_r, i, OP)?;
        *slot = rescale(&mut cfn, fu, slot)?;

        let fu = end_factors(
            rf(&net.bdr_l, a, OP)?,
            u0,
            ur,
            (rf(&net.cur_r, a, OP)?, vs),
            (rf(&net.cur_i, i, OP)?, vs),
        )?;
        let slot = mt(&mut net.bdr_l, a, OP)?;
        *slot = rescale(&mut cfn, fu, slot)?;
    }

    // Approximate cross-boundary derivatives to ensure twist compatibility.
    let (mut le, mut ri, mut bo, mut to) = (true, true, true, true);
    for i in 0..=k {
        // Get average of corner derivatives.
        let a = prev(i, k);
        let v = rf(&net.der_r, a, OP)?.knots().to_vec();
        let u = rf(&net.der_l, i, OP)?.knots().to_vec();
        let (v0, vs) = (at(&v, 0, OP)?, *v.last().ok_or_else(|| oob(OP))?);
        let (u0, ur) = (at(&u, 0, OP)?, *u.last().ok_or_else(|| oob(OP))?);

        let corner = |c1: (&Curve, f64), c2: (&Curve, f64)| -> Result<(bool, Vec3)> {
            let cd1 = deriv1(c1.0, c1.1, OP)?;
            let cd2 = deriv1(c2.0, c2.1, OP)?;
            let a = cd1 - cd2;
            let mag = a.length();
            Ok((mag > MODEL_TOL, combine2_pts(0.5, cd1, 0.5, cd2)))
        };

        let (off, d1) = corner((rf(&net.der_r, a, OP)?, v0), (rf(&net.der_l, i, OP)?, u0))?;
        if off {
            le = false;
            bo = false;
        }
        let (off, d2) = corner((rf(&net.der_l, i, OP)?, ur), (rf(&net.bdr_r, i, OP)?, v0))?;
        if off {
            bo = false;
            ri = false;
        }
        let (off, d3) = corner((rf(&net.bdr_r, i, OP)?, vs), (rf(&net.bdr_l, a, OP)?, ur))?;
        if off {
            ri = false;
            to = false;
        }
        let (off, d4) = corner((rf(&net.bdr_l, a, OP)?, u0), (rf(&net.der_r, a, OP)?, vs))?;
        if off {
            to = false;
            le = false;
        }

        // Now approximate cross-derivatives.
        if !bo {
            let c = mt(&mut net.der_l, i, OP)?;
            *c = approx_cross_boundary_derivs(c, d1, d2, eps)?;
        }
        if !ri {
            let c = mt(&mut net.bdr_r, i, OP)?;
            *c = approx_cross_boundary_derivs(c, d2, d3, 0.5 * eps)?;
        }
        if !to {
            let c = mt(&mut net.bdr_l, a, OP)?;
            *c = approx_cross_boundary_derivs(c, d4, d3, 0.5 * eps)?;
        }
        if !le {
            let c = mt(&mut net.der_r, a, OP)?;
            *c = approx_cross_boundary_derivs(c, d1, d4, eps)?;
        }
    }

    // Make boundary and approximated cross-derivatives compatible.
    for i in 0..=k {
        net.make_compatible(i, k)?;
    }

    // Not upstream (WR-461, #1170): the cross-boundary derivatives across the inner
    // curves are shortened where their cubic blend from the opposite boundary would cross
    // that boundary's tangent plane.
    limit_inner_cross_derivs(&mut net, k)?;

    // Fit bicubically blended Coons patches into each rectangular hole.
    let mut sur_a: Vec<Surface> = Vec::with_capacity(k + 1);
    for i in 0..=k {
        let a = prev(i, k);
        let mut bnd = CoonsBoundary {
            left: rf(&net.cur_r, a, OP)?.clone(),
            left_deriv: rf(&net.der_r, a, OP)?.clone(),
            right: rf(&net.cur_i, i, OP)?.clone(),
            right_deriv: rf(&net.bdr_r, i, OP)?.clone(),
            bottom: rf(&net.cur_l, i, OP)?.clone(),
            bottom_deriv: rf(&net.der_l, i, OP)?.clone(),
            top: rf(&net.cur_i, a, OP)?.clone(),
            top_deriv: rf(&net.bdr_l, a, OP)?.clone(),
        };
        let res = create_coons_boundary_crvs(&mut bnd, false);
        // The inputs are modified in place upstream.
        let CoonsBoundary {
            left,
            left_deriv,
            right,
            right_deriv,
            bottom,
            bottom_deriv,
            top,
            top_deriv,
        } = bnd;
        put(&mut net.cur_r, a, left, OP)?;
        put(&mut net.der_r, a, left_deriv, OP)?;
        put(&mut net.cur_i, i, right, OP)?;
        put(&mut net.bdr_r, i, right_deriv, OP)?;
        put(&mut net.cur_l, i, bottom, OP)?;
        put(&mut net.der_l, i, bottom_deriv, OP)?;
        put(&mut net.cur_i, a, top, OP)?;
        put(&mut net.bdr_l, a, top_deriv, OP)?;
        sur_a.push(res?);
    }

    // Merge knots along common boundaries.
    for i in 0..=k {
        let b = next(i, k);
        let mut kna = vec![
            rf(&sur_a, i, OP)?.v_knots().to_vec(),
            rf(&sur_a, b, OP)?.u_knots().to_vec(),
        ];
        let res = compatible_knot_array(&mut kna);
        // Knots within tolerance are merged in place in the surfaces' knot vectors.
        if let Some(kv) = kna.first() {
            let dst = mt(&mut sur_a, i, OP)?.v_knots_mut();
            if dst.len() == kv.len() {
                dst.copy_from_slice(kv);
            }
        }
        if let Some(ku) = kna.get(1) {
            let dst = mt(&mut sur_a, b, OP)?.u_knots_mut();
            if dst.len() == ku.len() {
                dst.copy_from_slice(ku);
            }
        }
        let knm = res?;
        let xl = rf(&knm, 0, OP)?;
        let xr = rf(&knm, 1, OP)?;
        if !xl.is_empty() {
            let s = insert_knots(rf(&sur_a, i, OP)?, xl, Direction::V)?;
            put(&mut sur_a, i, s, OP)?;
        }
        if !xr.is_empty() {
            let s = insert_knots(rf(&sur_a, b, OP)?, xr, Direction::U)?;
            put(&mut sur_a, b, s, OP)?;
        }
    }

    Ok(NSidedFill {
        surfaces: sur_a,
        center: cc,
        normal: nn,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::math::NOW;

    fn crv(pts: &[[f64; 3]], p: usize, u: Vec<f64>) -> Curve {
        Curve::new(
            pts.iter()
                .map(|q| CPoint::new(q[0], q[1], q[2], NOW))
                .collect(),
            p,
            u,
        )
        .unwrap()
    }

    fn arc_traj() -> Curve {
        crv(
            &[
                [0.0, 0.0, 0.0],
                [2.0, 0.0, 0.5],
                [4.0, 2.0, 1.0],
                [5.0, 5.0, 1.5],
            ],
            3,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        )
    }

    fn section() -> Curve {
        crv(
            &[[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        )
    }

    #[test]
    fn sweep_along_curve_interpolates_the_sections() {
        let t = arc_traj();
        let c = section();
        let s = create_sweep_scale(
            &t,
            &c,
            Vec3::Z,
            &SweepScaleOptions {
                e: 1e-2,
                ..SweepScaleOptions::default()
            },
        )
        .unwrap();
        // Swept in v: the first row of the net is the placed cross section.
        let (p, _) = s.degrees();
        assert_eq!(p, 2);
        let p0 = s.cpt(0, 0).unwrap().to_euclid();
        assert!(p0.length().is_finite());
    }

    /// A piece along which the profile's end stays put (a horn bend: profile radius equal
    /// to the bend's, its seam on the bend's centre) is skinned at the path's parameters,
    /// including a nonzero origin and a nonunit range; any other piece keeps the chord-length
    /// parameters of G1 skinning. Either way the certificate compares the right points.
    #[test]
    fn only_a_fixed_profile_end_skins_at_the_path_parameter() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::geom::extent1d::Extent1d;
        use crate::math::Point2;
        use crate::nurbs::b_spline_curve::{BSplineCurve, NurbCircleParam};
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::surface::procedural_sweep::ProceduralSweep;

        let mut path = BSplineCurve::create_circle_segment(
            3,
            &Axis2Placement::IDENTITY,
            10.0,
            0.0,
            90.0,
            NurbCircleParam::Quadratic,
        )
        .unwrap();
        path.edit_parameterization(&Extent1d::from_min_max(3.0, 11.0))
            .unwrap();
        // A circle of the bend's radius passes through the bend's centre (the origin);
        // only a seam there leaves the profile's end in place. Which seam that is follows
        // from the sweep's start frame, so read it from the net's own corners.
        let mut horns = 0;
        for (radius, start) in [
            (0.75, 0.0),
            (10.0, 0.0),
            (10.0, -90.0),
            (10.0, -180.0),
            (10.0, -270.0),
        ] {
            let profile = BSplineCurve::create_circle_segment(
                3,
                &Axis2Placement::new(Vec3::ZERO, Vec3::Y, Vec3::Z),
                radius,
                start,
                start + 360.0,
                NurbCircleParam::Quadratic,
            )
            .unwrap();
            let (net, trace) = BSplineSurface::create_sweep_surface_traced(
                &profile, &path, None, false, 1e-6, None, None,
            )
            .unwrap();
            let trace = trace.unwrap();
            let domain = net.natural_uv_domain();
            let horn = [domain.min().x, domain.max().x].iter().all(|&u| {
                net.evaluate_point(Point2::new(u, domain.min().y))
                    .unwrap()
                    .length()
                    <= 1e-9
            });
            assert_eq!(trace.path_parameters, vec![horn]);
            if radius > 1.0 && !horn {
                // the profile's interior meets the centre: a pole the face builder splits at
                continue;
            }
            horns += usize::from(horn);
            let definition = ProceduralSweep::create_path(&profile, &path, &trace, &net).unwrap();
            let motion = definition.path().unwrap();
            if horn {
                assert_eq!(domain.u_interval(), path.natural_interval());
                assert!(motion.nodes().iter().all(|&(v, t)| v == t));
            } else {
                assert_eq!(domain.u_interval(), Extent1d::from_min_max(0.0, 1.0));
            }
            let mut radial_error = 0.0_f64;
            let mut definition_error = 0.0_f64;
            for i in 0..32 {
                let fraction = (f64::from(i) + 0.31) / 32.0;
                let t = path.natural_interval().evaluate(fraction);
                let u = domain.u_interval().evaluate(fraction);
                for j in 0..16 {
                    let v = profile
                        .natural_interval()
                        .evaluate((f64::from(j) + 0.27) / 16.0);
                    let point = net.evaluate_point(Point2::new(u, v)).unwrap();
                    if horn {
                        let center = path.evaluate_point(t).unwrap();
                        radial_error = radial_error.max((point.distance(center) - radius).abs());
                    }
                    definition_error = definition_error.max(
                        point.distance(
                            definition
                                .evaluate_definition_point(Point2::new(u, v))
                                .unwrap(),
                        ),
                    );
                }
            }
            assert!(radial_error < 2e-5 * radius, "{radial_error}");
            assert!(definition_error <= definition.bound(), "{definition_error}");
        }
        assert_eq!(horns, 1);
    }

    #[test]
    fn linear_trajectory_gives_ruled_surface() {
        let t = crv(
            &[[0.0, 0.0, 0.0], [0.0, 0.0, 5.0]],
            1,
            vec![0.0, 0.0, 1.0, 1.0],
        );
        let c = section();
        let s = create_sweep_scale(
            &t,
            &c,
            Vec3::X,
            &SweepScaleOptions {
                deg: 1,
                dir: Direction::U,
                ..SweepScaleOptions::default()
            },
        )
        .unwrap();
        // Swapped: u is the sweep direction, linear.
        assert_eq!(s.degrees(), (1, 2));
    }

    #[test]
    fn bent_linear_trajectory_is_rejected() {
        let t = crv(
            &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
            1,
            vec![0.0, 0.0, 0.5, 1.0, 1.0],
        );
        let r = create_sweep_scale(&t, &section(), Vec3::Z, &SweepScaleOptions::default());
        assert!(matches!(
            r,
            Err(ref e) if matches!(e.nurbs_failure(), Some(NurbsFailure::BentLinearTrajectory))
        ));
    }

    #[test]
    fn sweep_scale_grades_long_span_between_tight_bends() {
        // Two r = 3.8 quarter-circle cubic bends flanking a 30 mm span bowed by 2e-6 mm
        // (curved beyond MODEL_TOL so linear_segs keeps all three in one curved piece).
        let r = 3.8_f64;
        let k = r * 4.0 * (2.0_f64.sqrt() - 1.0) / 3.0;
        let pts = [
            [0.0, -3.8, 0.0],
            [k, -3.8, 0.0],
            [3.8, -k, 0.0],
            [3.8, 0.0, 0.0],
            [3.8 - 2e-6, 10.0, 0.0],
            [3.8 - 2e-6, 20.0, 0.0],
            [3.8, 30.0, 0.0],
            [3.8, 30.0 + k, 0.0],
            [k, 33.8, 0.0],
            [0.0, 33.8, 0.0],
        ];
        let knots = vec![
            0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0, 3.0,
        ];
        let traj = crv(&pts, 3, knots);
        // A vertical line segment at the trajectory origin (x = 0, y = 0, z in [0, 4]).
        let prof = crv(
            &[[0.0, 0.0, 0.0], [0.0, 0.0, 4.0]],
            1,
            vec![0.0, 0.0, 1.0, 1.0],
        );
        let s = create_sweep_scale(
            &traj,
            &prof,
            Vec3::Z,
            &SweepScaleOptions {
                deg: 3,
                dir: Direction::U,
                e: 1e-6,
                ..SweepScaleOptions::default()
            },
        )
        .unwrap();
        let (u0, u1) = (s.u_knots()[0], *s.u_knots().last().unwrap());
        // Sample along the v = 0 boundary (which traces the trajectory itself) and verify
        // the middle of the 30 mm side stays near x = 3.8 instead of bowing > 10 mm inward.
        let mut max_mid_err = 0.0_f64;
        for i in 0..=64 {
            let u = u0 + (u1 - u0) * (f64::from(i) / 64.0);
            let p = s.eval(u, 0.0, Side::Left, Side::Left).unwrap();
            if p.y > 5.0 && p.y < 25.0 {
                max_mid_err = max_mid_err.max((p.x - 3.8).abs());
            }
        }
        assert!(
            max_mid_err < 1e-3,
            "swept surface bowed off the 30 mm straight span by {max_mid_err} mm"
        );
    }

    #[test]
    fn grade_curved_params_respects_max_graded_pts_cap() {
        // Gentle curved span with many alternating short and long parameter intervals
        // near `MAX_GRADED_PTS`: splits must stop before the remaining unprocessed
        // endpoints would push the total station count past `MAX_GRADED_PTS`.
        let seg = crv(
            &[
                [0.0, 0.0, 0.0],
                [30.0, 2.0, 0.0],
                [70.0, 2.0, 0.0],
                [100.0, 0.0, 0.0],
            ],
            3,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        );
        let initial_len = MAX_GRADED_PTS - 8;
        let mut raw = Vec::new();
        let mut acc = 0.0_f64;
        raw.push(0.0);
        for i in 0..(initial_len - 1) {
            acc += if i % 2 == 0 { 1.0 } else { 10.0 };
            raw.push(acc);
        }
        let pars: Vec<f64> = raw.into_iter().map(|v| v / acc).collect();
        let graded = grade_curved_params(&seg, pars.clone(), 1e-3).unwrap();
        assert!(
            graded.len() <= MAX_GRADED_PTS,
            "graded stations {} exceeded MAX_GRADED_PTS ({MAX_GRADED_PTS})",
            graded.len()
        );
        assert!(graded.windows(2).all(|w| w[0] < w[1]));
        for &orig in &pars {
            assert!(
                graded.iter().any(|&t| (t - orig).abs() < 1e-14),
                "lost original parameter {orig}"
            );
        }
    }

    fn triangle() -> Vec<Curve> {
        let p = [[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [2.0, 3.5, 0.0]];
        (0..3)
            .map(|i| {
                let a = p[i];
                let b = p[(i + 1) % 3];
                let m = [
                    0.5 * (a[0] + b[0]),
                    0.5 * (a[1] + b[1]),
                    0.5 * (a[2] + b[2]) + 0.3,
                ];
                crv(&[a, m, b], 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0])
            })
            .collect()
    }

    #[test]
    fn fills_a_three_sided_hole() {
        let mut cur = triangle();
        let f = fill_n_sided_hole(&mut cur, None, 1.0, None).unwrap();
        assert_eq!(f.surfaces.len(), 3);
        assert!((f.normal.length() - 1.0).abs() < 1e-12);
        for s in &f.surfaces {
            let (p, q) = s.degrees();
            assert!(p >= 3 && q >= 3);
        }
    }

    #[test]
    fn too_few_or_open_boundaries_are_rejected() {
        let mut two: Vec<Curve> = triangle().into_iter().take(2).collect();
        assert!(fill_n_sided_hole(&mut two, None, 1.0, None).is_err());
        let mut cur = triangle();
        cur[1] = crv(
            &[[4.0, 0.5, 0.0], [3.0, 2.0, 0.0], [2.0, 3.5, 0.0]],
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        );
        let r = fill_n_sided_hole(&mut cur, None, 1.0, None);
        assert!(matches!(
            r,
            Err(ref e) if matches!(e.nurbs_failure(), Some(NurbsFailure::Input))
        ));
    }

    #[test]
    fn absurd_degrees_are_errors() {
        // fuzz (nlib.srf_adv_p6 fuzz00016, fuzz00101): degrees of i64::MAX reached the
        // curve tools and the cross tangent sampling.
        let t = arc_traj();
        let c = section();
        let opts = SweepScaleOptions {
            e: 1e-2,
            deg: i64::MAX as usize,
            ..SweepScaleOptions::default()
        };
        assert!(create_sweep_scale(&t, &c, Vec3::Z, &opts).is_err());
        let bad = Curve::new(c.cpts().to_vec(), i64::MAX as usize, c.knots().to_vec()).unwrap();
        let opts = SweepScaleOptions {
            e: 1e-2,
            ..SweepScaleOptions::default()
        };
        assert!(create_sweep_scale(&t, &bad, Vec3::Z, &opts).is_err());
        assert!(create_sweep_scale(&bad, &c, Vec3::Z, &opts).is_err());
    }
}
