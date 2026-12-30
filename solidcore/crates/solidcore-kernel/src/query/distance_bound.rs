//! Certified lower bounds on the distance from a point to a face or its supporting surface.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use cad_geom::interval::{box3, norm3_upper};

use crate::blend::fillet_section::interval::{round_down, round_up, Ivl};
use crate::curve::curve::CurveKind;
use crate::curve::spline_projection::bezier_spans;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::math::{gamma, NOW, NOZ};
use crate::query::api_queries::face_get_boundary_loops;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::{edge, Brep, FaceId};
use crate::{Result, SolidError};

type Box3 = [Ivl; 3];
type SplitBezier<const K: usize> = (Vec<[Ivl; K]>, Vec<[Ivl; K]>);

/// Four exact Pythagorean ray directions tried for interval-certified integer winding.
const WINDING_RAYS: [(f64, f64); 4] = [(1.0, 0.0), (0.0, 1.0), (4.0, 3.0), (3.0, -4.0)];

pub use crate::surface::distance_bound::{
    bspline_curve_distance_lower_bound, measurable, pieces_about, plane_distance_lower_bound,
    plane_side_distance_lower_bound, quotient_error, sphere_distance_lower_bound,
    surface_distance_lower_bound, surface_solve_distance_lower_bound, BezierPatches, Piece,
    MAX_PATCHES,
};

/// Maximum 1D de Casteljau subdivisions for a single curved boundary edge in the trimmed-plane
/// distance and winding checks.
const MAX_CURVE_SPLITS: usize = 256;

/// Operation label for cancellation errors during trimmed-planar boundary proofs.
const TRIMMED_OP: &str = "query::distance_bound::trimmed_planar_face_distance_lower_bound";

/// A certified lower bound of the distance from `p` to face `f` of `b`: no point of the face
/// is nearer to `p`. The face is bounded by its surface over the face's UV box (its trims
/// lie inside it): [`surface_distance_lower_bound`] on them; when a planar face's untrimmed UV
/// box falls short of `want`, [`trimmed_planar_face_distance_lower_bound`] tightens the bound
/// against the face's boundary loops if `p`'s projection onto the plane is proved outside the
/// trimmed face.
///
/// # Errors
///
/// `InvalidInput` for a face without a surface; those of [`surface_distance_lower_bound`].
pub fn face_distance_lower_bound(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    p: Point3,
    want: f64,
) -> Result<f64> {
    let face = b.face(f)?;
    let surf = face.surface.as_ref().ok_or_else(|| {
        SolidError::invalid_input(
            "query::distance_bound::face_distance_lower_bound",
            "a face without a surface",
        )
    })?;
    let is_plane = matches!(surf.kind(), SurfaceKind::Plane(_));
    let mut lo = surface_distance_lower_bound(k, surf, Some(&face.uv_domain), p, want)?;
    if is_plane && lo < want {
        if let Some(trimmed) = trimmed_planar_face_distance_lower_bound(k, b, f, p, want)? {
            lo = lo.max(trimmed);
        }
    }
    Ok(lo)
}

/// A certified lower bound on the distance from `p` to a trimmed planar face `f` of `b` when
/// `p`'s orthogonal projection onto `f`'s plane is proved strictly outside `f`'s boundary loops.
///
/// Any path in `f`'s plane from an outside projection `q` to a point `x` of `f` crosses `f`'s
/// boundary `∂f` at some `b` with `|q - b| <= |q - x|`, hence `|p - x| >= |p - b| >= dist(p, ∂f)`.
/// Outside classification is certified in rounded interval arithmetic by exact integer ray-crossing
/// winding (`W == 0`) over all boundary loops with each edge widened by its tolerance and curve
/// enclosure error (so homotopy invariance keeps the winding number exact even for tolerant edges).
///
/// Returns `Ok(None)` when `f` is not planar, `p`'s projection lies inside (or cannot be proved
/// outside) `f`, any boundary edge cannot be enclosed, or a loop is not closed: callers fall back
/// to the untrimmed plane/patch lower bound.
///
/// # Errors
///
/// Only cancellation/out-of-fuel or invalid topology lookups from `b`.
pub fn trimmed_planar_face_distance_lower_bound(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    p: Point3,
    want: f64,
) -> Result<Option<f64>> {
    k.check_cancelled(TRIMMED_OP)?;
    if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite() && want.is_finite() && want >= 0.0) {
        return Ok(None);
    }
    let Some(SurfaceKind::Plane(plane)) = b.face(f)?.surface.as_ref().map(Surface::kind) else {
        return Ok(None);
    };
    let Some(proj) = PlaneProj::new(plane) else {
        return Ok(None);
    };
    let Some(q) = proj.project(box3::boxed(p.to_array())) else {
        return Ok(None);
    };
    let loops = match face_get_boundary_loops(b, f) {
        Ok(loops) => loops,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let Some(closed_loops) = collect_closed_loops(k, b, &loops)? else {
        return Ok(None);
    };
    // 1. Certified 3D lower bound from `p` to every boundary segment (less each edge's pad).
    let mut min_dist = f64::INFINITY;
    for lp in &closed_loops {
        for seg in lp {
            k.check_cancelled(TRIMMED_OP)?;
            let Some(d) = seg_3d_distance_lower_bound(k, seg, p, want)? else {
                return Ok(None);
            };
            min_dist = min_dist.min(d);
            if !(min_dist > 0.0 && min_dist.is_finite()) {
                return Ok(None);
            }
        }
    }
    if !(min_dist > 0.0 && min_dist.is_finite()) {
        return Ok(None);
    }
    // 2. Certify that `q` is strictly outside `f` via exact integer winding on 4 Pythagorean rays.
    for (rc, rs) in WINDING_RAYS {
        k.check_cancelled(TRIMMED_OP)?;
        match certified_winding(k, &closed_loops, &proj, q, rc, rs)? {
            RayOutcome::Exact(0) => return Ok(Some(min_dist)),
            RayOutcome::Exact(_) => return Ok(None),
            RayOutcome::Ambiguous => {}
        }
    }
    Ok(None)
}

/// Affine orthogonal projection onto a plane `(O, X, Y)` in rounded interval arithmetic, together
/// with upper bounds on the Euclidean-to-coordinate scale along `u` and `v`.
struct PlaneProj {
    o: Box3,
    row_u: Box3,
    row_v: Box3,
    scale_u: f64,
    scale_v: f64,
}

impl PlaneProj {
    fn new(plane: &crate::surface::plane::Plane) -> Option<Self> {
        let at = plane.position();
        let o = box3::boxed(at.origin().to_array());
        let x = box3::boxed(at.x_axis().to_array());
        let y = box3::boxed(at.y_axis().to_array());
        let g00 = box3::dot(x, x);
        let g01 = box3::dot(x, y);
        let g11 = box3::dot(y, y);
        let det = g00.mul_ulp(g11).sub_ulp(g01.mul_ulp(g01));
        if !(det.lo > 0.0 && det.is_finite()) {
            return None;
        }
        let [x0, x1, x2] = x;
        let [y0, y1, y2] = y;
        let row_u = [
            g11.mul_ulp(x0).sub_ulp(g01.mul_ulp(y0)).div_ulp(det),
            g11.mul_ulp(x1).sub_ulp(g01.mul_ulp(y1)).div_ulp(det),
            g11.mul_ulp(x2).sub_ulp(g01.mul_ulp(y2)).div_ulp(det),
        ];
        let row_v = [
            g00.mul_ulp(y0).sub_ulp(g01.mul_ulp(x0)).div_ulp(det),
            g00.mul_ulp(y1).sub_ulp(g01.mul_ulp(x1)).div_ulp(det),
            g00.mul_ulp(y2).sub_ulp(g01.mul_ulp(x2)).div_ulp(det),
        ];
        if !row_u.iter().all(|c| c.is_finite()) || !row_v.iter().all(|c| c.is_finite()) {
            return None;
        }
        let scale_u = norm3_upper(row_u.map(Ivl::mag));
        let scale_v = norm3_upper(row_v.map(Ivl::mag));
        if !(scale_u.is_finite() && scale_v.is_finite()) {
            return None;
        }
        Some(Self {
            o,
            row_u,
            row_v,
            scale_u,
            scale_v,
        })
    }

    fn project(&self, pt: Box3) -> Option<[Ivl; 2]> {
        let d = box3::subtract(pt, self.o);
        let u = box3::dot(self.row_u, d);
        let v = box3::dot(self.row_v, d);
        (u.is_finite() && v.is_finite()).then_some([u, v])
    }
}

/// One directed rational 3D Bézier segment of a planar face's boundary loop.
struct Seg3D {
    /// Homogeneous control points `[w*x, w*y, w*z, w]` with `w > 0`.
    ctrl: Vec<[f64; 4]>,
    /// Certified Euclidean pad covering edge tolerance and curve enclosure rounding.
    pad: f64,
}

fn dehomogenize(c: [f64; 4]) -> Option<Point3> {
    let [hx, hy, hz, hw] = c;
    if !(hw > 0.0 && hw.is_finite()) {
        return None;
    }
    let p = Point3::new(hx / hw, hy / hw, hz / hw);
    (p.x.is_finite() && p.y.is_finite() && p.z.is_finite()).then_some(p)
}

fn dehomogenize_ivl(c: [f64; 4]) -> Option<Box3> {
    let [hx, hy, hz, hw] = c;
    if !(hw > 0.0 && hw.is_finite()) {
        return None;
    }
    let w = Ivl::from(hw);
    let x = Ivl::from(hx).div_ulp(w);
    let y = Ivl::from(hy).div_ulp(w);
    let z = Ivl::from(hz).div_ulp(w);
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some([x, y, z])
}

/// Converts every loop of `loops` into a closed sequence of certified 3D rational Bézier
/// segments, inserting tiny closing segments where consecutive edges meet within their tolerances.
fn collect_closed_loops(
    k: &Kernel,
    b: &Brep,
    loops: &crate::query::api_queries::BoundaryLoops,
) -> Result<Option<Vec<Vec<Seg3D>>>> {
    let body_tol = b.tolerance();
    if !(body_tol.is_finite() && body_tol >= 0.0) {
        return Ok(None);
    }
    let mut iter = loops
        .edges
        .iter()
        .copied()
        .zip(loops.orientations.iter().copied());
    let mut out = Vec::new();
    for &count in &loops.edge_counts {
        let mut raw_segs = Vec::new();
        for _ in 0..count {
            k.check_cancelled(TRIMMED_OP)?;
            let Some((e, orient)) = iter.next() else {
                return Ok(None);
            };
            let Some(edge_segs) = edge_to_bezier_segs(k, b, e, orient, body_tol)? else {
                return Ok(None);
            };
            raw_segs.extend(edge_segs);
        }
        if raw_segs.is_empty() {
            return Ok(None);
        }
        let mut closed = Vec::new();
        let n = raw_segs.len();
        for i in 0..n {
            k.check_cancelled(TRIMMED_OP)?;
            let Some(cur) = raw_segs.get(i) else {
                return Ok(None);
            };
            let next_idx = if i + 1 == n { 0 } else { i + 1 };
            let Some(next) = raw_segs.get(next_idx) else {
                return Ok(None);
            };
            let (Some(&cur_end), Some(&next_start)) = (cur.ctrl.last(), next.ctrl.first()) else {
                return Ok(None);
            };
            let (Some(a), Some(c)) = (dehomogenize(cur_end), dehomogenize(next_start)) else {
                return Ok(None);
            };
            let gap = (a - c).length();
            let allow = round_up((cur.pad + next.pad) * 2.0 + 4.0 * body_tol);
            if !gap.is_finite() || gap > allow {
                return Ok(None);
            }
            closed.push(Seg3D {
                ctrl: cur.ctrl.clone(),
                pad: cur.pad,
            });
            if gap > 0.0 {
                closed.push(Seg3D {
                    ctrl: vec![[a.x, a.y, a.z, 1.0], [c.x, c.y, c.z, 1.0]],
                    pad: round_up(cur.pad.max(next.pad)),
                });
            }
        }
        out.push(closed);
    }
    Ok((!out.is_empty()).then_some(out))
}

fn edge_to_bezier_segs(
    k: &Kernel,
    b: &Brep,
    e: crate::topology::EdgeId,
    orient: OrientType,
    body_tol: f64,
) -> Result<Option<Vec<Seg3D>>> {
    let tol_e = edge::tolerance(b, e)?.max(body_tol);
    let ivl = edge::interval(b, e)?;
    if !(tol_e.is_finite()
        && tol_e >= 0.0
        && ivl.min().is_finite()
        && ivl.max().is_finite()
        && ivl.min() < ivl.max())
    {
        return Ok(None);
    }
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    match curve.kind() {
        CurveKind::Line(line) => {
            let Some(([a, c], gap)) = line.segment_gap_over(&ivl) else {
                return Ok(None);
            };
            let pad = round_up(tol_e + gap);
            if !pad.is_finite() {
                return Ok(None);
            }
            let (s, t) = if orient == OrientType::Same {
                (a, c)
            } else {
                (c, a)
            };
            Ok(Some(vec![Seg3D {
                ctrl: vec![[s.x, s.y, s.z, 1.0], [t.x, t.y, t.z, 1.0]],
                pad,
            }]))
        }
        CurveKind::BSpline(bs) => {
            let Some(nurb) = bs.gw_nurb() else {
                return Ok(None);
            };
            nurb_to_bezier_segs(nurb, ivl.min(), ivl.max(), orient, tol_e, None)
        }
        CurveKind::Ellipse(el) => {
            let mut copy = el.clone();
            if copy.base.gw_nurb().is_none() {
                match copy.make_nurb(k) {
                    Ok(()) => {}
                    Err(err) if err.is_unported_or_cancelled() => return Err(err),
                    Err(_) => return Ok(None),
                }
            }
            let Some(nurb) = copy.base.gw_nurb() else {
                return Ok(None);
            };
            nurb_to_bezier_segs(
                nurb,
                ivl.min(),
                ivl.max(),
                orient,
                tol_e,
                Some(el.position.origin()),
            )
        }
        _ => Ok(None),
    }
}

fn nurb_to_bezier_segs(
    nurb: &crate::nurbs::crv_basic::Curve,
    t0: f64,
    t1: f64,
    orient: OrientType,
    tol_e: f64,
    analytic_origin: Option<Point3>,
) -> Result<Option<Vec<Seg3D>>> {
    let deg = nurb.degree();
    let knots = nurb.knots();
    let (Some(&k_lo), Some(&k_hi)) = (knots.first(), knots.last()) else {
        return Ok(None);
    };
    if deg == 0 || !k_lo.is_finite() || !k_hi.is_finite() || t0 < k_lo || t1 > k_hi {
        return Ok(None);
    }
    let trimmed = if t0 == k_lo && t1 == k_hi {
        nurb.clone()
    } else {
        match nurb.extract_seg(t0, t1) {
            Ok(sub) => sub,
            Err(err) if err.is_unported_or_cancelled() => return Err(err),
            Err(_) => return Ok(None),
        }
    };
    let mut hom_size = 0.0_f64;
    let mut w_min = f64::INFINITY;
    let mut w_max = 0.0_f64;
    let mut euclid_size = 0.0_f64;
    let mut hom = Vec::new();
    for cp in trimmed.cpts() {
        if cp.z == NOZ {
            return Ok(None);
        }
        let w = if cp.w == NOW { 1.0 } else { cp.w };
        if !(cp.x.is_finite() && cp.y.is_finite() && cp.z.is_finite() && w.is_finite() && w > 0.0) {
            return Ok(None);
        }
        let (ex, ey, ez) = (cp.x / w, cp.y / w, cp.z / w);
        if !(ex.is_finite() && ey.is_finite() && ez.is_finite()) {
            return Ok(None);
        }
        hom_size = hom_size
            .max(cp.x.abs())
            .max(cp.y.abs())
            .max(cp.z.abs())
            .max(w);
        w_min = w_min.min(w);
        w_max = w_max.max(w);
        euclid_size = euclid_size.max(ex.abs()).max(ey.abs()).max(ez.abs());
        hom.push([cp.x, cp.y, cp.z, w]);
    }
    let mut spans = match bezier_spans(deg, trimmed.knots(), &hom) {
        Ok(s) => s,
        Err(err) if err.is_unported_or_cancelled() => return Err(err),
        Err(_) => return Ok(None),
    };
    if spans.is_empty() {
        return Ok(None);
    }
    for span in &spans {
        for &[hx, hy, hz, w] in span {
            if !(hx.is_finite() && hy.is_finite() && hz.is_finite() && w.is_finite() && w > 0.0) {
                return Ok(None);
            }
            let (ex, ey, ez) = (hx / w, hy / w, hz / w);
            if !(ex.is_finite() && ey.is_finite() && ez.is_finite()) {
                return Ok(None);
            }
            hom_size = hom_size.max(hx.abs()).max(hy.abs()).max(hz.abs()).max(w);
            w_min = w_min.min(w);
            w_max = w_max.max(w);
            euclid_size = euclid_size.max(ex.abs()).max(ey.abs()).max(ez.abs());
        }
    }
    let mut hom_err = gamma(16 * (deg + 1)) * hom_size;
    if let Some(o) = analytic_origin {
        let far = o.x.abs().max(o.y.abs()).max(o.z.abs());
        hom_err += gamma(32) * (2.0 * hom_size + far * w_max.max(1.0));
    }
    let Some(coord_err) = quotient_error(hom_err, w_min, euclid_size) else {
        return Ok(None);
    };
    // Per-coordinate L_inf error converted to Euclidean L2 error by an upper bound on sqrt(3).
    let form_err = round_up(1.732_050_807_568_877_4 * coord_err);
    let pad = round_up(tol_e + form_err);
    if !(pad.is_finite() && pad >= 0.0) {
        return Ok(None);
    }
    if orient == OrientType::Opposite {
        spans.reverse();
        for span in &mut spans {
            span.reverse();
        }
    }
    Ok(Some(
        spans.into_iter().map(|ctrl| Seg3D { ctrl, pad }).collect(),
    ))
}

/// Certified 3D distance lower bound from `p` to a segment `seg`, minus `seg.pad`.
fn seg_3d_distance_lower_bound(
    k: &Kernel,
    seg: &Seg3D,
    p: Point3,
    want: f64,
) -> Result<Option<f64>> {
    let raw = match seg.ctrl.as_slice() {
        &[a, c] => match line_3d_distance_lower_bound(a, c, p) {
            Some(v) => v,
            None => return Ok(None),
        },
        ctrl if ctrl.len() >= 3 => {
            match bezier_3d_distance_lower_bound(k, ctrl, p, round_up(want + seg.pad))? {
                Some(v) => v,
                None => return Ok(None),
            }
        }
        _ => return Ok(None),
    };
    let d = round_down(raw - seg.pad);
    Ok(d.is_finite().then_some(d.max(0.0)))
}

/// Exact interval lower bound on the Euclidean distance from `p` to the straight line segment
/// joining `a` and `c` (homogeneous control points).
fn line_3d_distance_lower_bound(a: [f64; 4], c: [f64; 4], p: Point3) -> Option<f64> {
    let pa = dehomogenize_ivl(a)?;
    let pc = dehomogenize_ivl(c)?;
    let pv = box3::boxed(p.to_array());
    let u = box3::subtract(pc, pa);
    let w = box3::subtract(pv, pa);
    let uu = box3::dot(u, u);
    let t = if uu.lo > 0.0 && uu.is_finite() {
        let raw = box3::dot(w, u).div_ulp(uu);
        if !raw.is_finite() {
            return None;
        }
        Ivl::checked(raw.lo.clamp(0.0, 1.0), raw.hi.clamp(0.0, 1.0))
    } else {
        Ivl::checked(0.0, 1.0)
    };
    // Closest point on the segment is enclosed by `(1 - t) * pa + t * pc`.
    let one_minus_t = Ivl::from(1.0).sub_ulp(t);
    let closest = box3::add(box3::scale(pa, one_minus_t), box3::scale(pc, t));
    let diff = box3::subtract(pv, closest);
    let dist = box3::norm(diff).lo;
    dist.is_finite().then_some(dist.max(0.0))
}

#[derive(Clone)]
struct Bez3Node {
    /// Homogeneous interval control points `[hx, hy, hz, hw]`.
    ctrl: Vec<[Ivl; 4]>,
    lower: f64,
}

impl PartialEq for Bez3Node {
    fn eq(&self, other: &Self) -> bool {
        self.lower.total_cmp(&other.lower) == Ordering::Equal
    }
}
impl Eq for Bez3Node {}
impl PartialOrd for Bez3Node {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Bez3Node {
    fn cmp(&self, other: &Self) -> Ordering {
        other.lower.total_cmp(&self.lower)
    }
}

fn bez3_hull_lower(ctrl: &[[Ivl; 4]], p: Box3) -> Option<f64> {
    let mut b: Option<Box3> = None;
    for &[hx, hy, hz, hw] in ctrl {
        if !(hw.lo > 0.0 && hw.is_finite()) {
            return None;
        }
        let pt = [hx.div_ulp(hw), hy.div_ulp(hw), hz.div_ulp(hw)];
        if !pt.iter().all(|c| c.is_finite()) {
            return None;
        }
        b = Some(match b {
            None => pt,
            Some([bx, by, bz]) => [bx.hull(pt[0]), by.hull(pt[1]), bz.hull(pt[2])],
        });
    }
    let hull = b?;
    let diff = box3::subtract(p, hull);
    let lo = box3::norm(diff).lo;
    lo.is_finite().then_some(lo.max(0.0))
}

fn split_ivl_bezier<const K: usize>(ctrl: &[[Ivl; K]]) -> Option<SplitBezier<K>> {
    let n = ctrl.len();
    if n < 2 {
        return None;
    }
    let mut work = ctrl.to_vec();
    let mut left = Vec::new();
    let mut right = Vec::new();
    left.push(*work.first()?);
    right.push(*work.last()?);
    let half = Ivl::from(0.5);
    for level in 1..n {
        let len = n - level;
        let mut next = Vec::new();
        for i in 0..len {
            let a = work.get(i)?;
            let b = work.get(i + 1)?;
            let mut m = [Ivl::from(0.0); K];
            for (slot, (&av, &bv)) in m.iter_mut().zip(a.iter().zip(b.iter())) {
                let mid = av.add_ulp(bv).mul_ulp(half);
                if !mid.is_finite() {
                    return None;
                }
                *slot = mid;
            }
            next.push(m);
        }
        left.push(*next.first()?);
        right.push(*next.last()?);
        work = next;
    }
    right.reverse();
    Some((left, right))
}

/// Certified 3D distance lower bound from `p` to a rational 3D Bézier curve via interval
/// de Casteljau subdivision.
fn bezier_3d_distance_lower_bound(
    k: &Kernel,
    ctrl: &[[f64; 4]],
    p: Point3,
    want: f64,
) -> Result<Option<f64>> {
    let pv = box3::boxed(p.to_array());
    let init: Vec<[Ivl; 4]> = ctrl
        .iter()
        .map(|&[x, y, z, w]| [Ivl::from(x), Ivl::from(y), Ivl::from(z), Ivl::from(w)])
        .collect();
    let Some(lower) = bez3_hull_lower(&init, pv) else {
        return Ok(None);
    };
    let mut heap = BinaryHeap::new();
    heap.push(Bez3Node { ctrl: init, lower });
    for _ in 0..MAX_CURVE_SPLITS {
        k.check_cancelled(TRIMMED_OP)?;
        let Some(top) = heap.peek() else {
            return Ok(None);
        };
        if top.lower >= want {
            return Ok(Some(top.lower));
        }
        let Some(node) = heap.pop() else {
            return Ok(None);
        };
        let Some((left, right)) = split_ivl_bezier(&node.ctrl) else {
            return Ok(None);
        };
        let (Some(l_lo), Some(r_lo)) = (bez3_hull_lower(&left, pv), bez3_hull_lower(&right, pv))
        else {
            return Ok(None);
        };
        heap.push(Bez3Node {
            ctrl: left,
            lower: l_lo,
        });
        heap.push(Bez3Node {
            ctrl: right,
            lower: r_lo,
        });
    }
    Ok(heap.peek().map(|n| n.lower))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RayOutcome {
    Exact(i32),
    Ambiguous,
}

/// Certified integer winding number of `q` with respect to all closed loops on ray direction
/// `(rc, rs)`.
fn certified_winding(
    k: &Kernel,
    loops: &[Vec<Seg3D>],
    proj: &PlaneProj,
    q: [Ivl; 2],
    rc: f64,
    rs: f64,
) -> Result<RayOutcome> {
    let c_ivl = Ivl::from(rc);
    let s_ivl = Ivl::from(rs);
    let mut total = 0_i32;
    for lp in loops {
        for seg in lp {
            k.check_cancelled(TRIMMED_OP)?;
            match seg_ray_winding(k, seg, proj, q, c_ivl, s_ivl, rc, rs)? {
                RayOutcome::Exact(delta) => {
                    let Some(sum) = total.checked_add(delta) else {
                        return Ok(RayOutcome::Ambiguous);
                    };
                    total = sum;
                }
                RayOutcome::Ambiguous => return Ok(RayOutcome::Ambiguous),
            }
        }
    }
    Ok(RayOutcome::Exact(total))
}

/// Widens interval `x` symmetrically by `pad >= 0` using outward rounding.
fn widen_ivl(x: Ivl, pad: f64) -> Option<Ivl> {
    if !(x.is_finite() && pad.is_finite() && pad >= 0.0) {
        return None;
    }
    let p = Ivl::checked(-pad, pad);
    let out = x.add_ulp(p);
    out.is_finite().then_some(out)
}

fn seg_ray_winding(
    k: &Kernel,
    seg: &Seg3D,
    proj: &PlaneProj,
    q: [Ivl; 2],
    c_ivl: Ivl,
    s_ivl: Ivl,
    rc: f64,
    rs: f64,
) -> Result<RayOutcome> {
    let pad_u = round_up((rc.abs() * proj.scale_u + rs.abs() * proj.scale_v) * seg.pad);
    let pad_v = round_up((rs.abs() * proj.scale_u + rc.abs() * proj.scale_v) * seg.pad);
    if !(pad_u.is_finite() && pad_v.is_finite()) {
        return Ok(RayOutcome::Ambiguous);
    }
    let project_rot = |cp: [f64; 4]| -> Option<([Ivl; 2], f64)> {
        let pt = dehomogenize_ivl(cp)?;
        let [u, v] = proj.project(pt)?;
        let du = u.sub_ulp(q[0]);
        let dv = v.sub_ulp(q[1]);
        let ur = c_ivl.mul_ulp(du).sub_ulp(s_ivl.mul_ulp(dv));
        let vr = s_ivl.mul_ulp(du).add_ulp(c_ivl.mul_ulp(dv));
        (ur.is_finite() && vr.is_finite()).then_some(([ur, vr], cp[3]))
    };

    // Fast exact path for degree-1 line segments.
    if let &[a, c] = seg.ctrl.as_slice() {
        let (Some(([su, sv], _)), Some(([eu, ev], _))) = (project_rot(a), project_rot(c)) else {
            return Ok(RayOutcome::Ambiguous);
        };
        let (Some(su_w), Some(sv_w), Some(eu_w), Some(ev_w)) = (
            widen_ivl(su, pad_u),
            widen_ivl(sv, pad_v),
            widen_ivl(eu, pad_u),
            widen_ivl(ev, pad_v),
        ) else {
            return Ok(RayOutcome::Ambiguous);
        };
        let bu = su_w.hull(eu_w);
        let bv = sv_w.hull(ev_w);
        if bv.hi < 0.0 || bv.lo > 0.0 || bu.hi < 0.0 {
            return Ok(RayOutcome::Exact(0));
        }
        let s_below = sv_w.hi < 0.0;
        let s_above = sv_w.lo > 0.0;
        let e_below = ev_w.hi < 0.0;
        let e_above = ev_w.lo > 0.0;
        if (s_below && e_below) || (s_above && e_above) {
            return Ok(RayOutcome::Exact(0));
        }
        if !((s_below && e_above) || (s_above && e_below)) {
            return Ok(RayOutcome::Ambiguous);
        }
        if bu.lo > 0.0 {
            return Ok(RayOutcome::Exact(if s_below { 1 } else { -1 }));
        }
        // Segment crosses `v' = 0` while straddling `u' = 0`: solve exact crossing `u_cross`.
        let denom = ev.sub_ulp(sv);
        if !(denom.lo > 0.0 || denom.hi < 0.0) {
            return Ok(RayOutcome::Ambiguous);
        }
        let neg_sv_w = Ivl::checked(-sv_w.hi, -sv_w.lo);
        let t = neg_sv_w.div_ulp(denom);
        if !t.is_finite() {
            return Ok(RayOutcome::Ambiguous);
        }
        let t = Ivl::checked(t.lo.clamp(0.0, 1.0), t.hi.clamp(0.0, 1.0));
        let one_minus_t = Ivl::from(1.0).sub_ulp(t);
        let u_cross = one_minus_t.mul_ulp(su_w).add_ulp(t.mul_ulp(eu_w));
        if !u_cross.is_finite() {
            return Ok(RayOutcome::Ambiguous);
        }
        return Ok(if u_cross.lo > 0.0 {
            RayOutcome::Exact(if s_below { 1 } else { -1 })
        } else if u_cross.hi < 0.0 {
            RayOutcome::Exact(0)
        } else {
            RayOutcome::Ambiguous
        });
    }

    // General degree >= 2 rational 2D Bézier segment via interval de Casteljau subdivision.
    let mut hom2 = Vec::new();
    for &cp in &seg.ctrl {
        let Some(([ur, vr], hw)) = project_rot(cp) else {
            return Ok(RayOutcome::Ambiguous);
        };
        let w = Ivl::from(hw);
        let hu = ur.mul_ulp(w);
        let hv = vr.mul_ulp(w);
        if !(hu.is_finite() && hv.is_finite() && w.lo > 0.0 && w.is_finite()) {
            return Ok(RayOutcome::Ambiguous);
        }
        hom2.push([hu, hv, w]);
    }
    let mut stack = vec![hom2];
    let mut splits = 0usize;
    let mut delta = 0_i32;
    while let Some(piece) = stack.pop() {
        k.check_cancelled(TRIMMED_OP)?;
        let Some((bu, bv, sv, ev)) = bez2_widened_bounds(&piece, pad_u, pad_v) else {
            return Ok(RayOutcome::Ambiguous);
        };
        if bv.hi < 0.0 || bv.lo > 0.0 || bu.hi < 0.0 {
            continue;
        }
        if bu.lo > 0.0 {
            let s_below = sv.hi < 0.0;
            let s_above = sv.lo > 0.0;
            let e_below = ev.hi < 0.0;
            let e_above = ev.lo > 0.0;
            if (s_below && e_below) || (s_above && e_above) {
                continue;
            }
            if s_below && e_above {
                let Some(next) = delta.checked_add(1) else {
                    return Ok(RayOutcome::Ambiguous);
                };
                delta = next;
                continue;
            }
            if s_above && e_below {
                let Some(next) = delta.checked_sub(1) else {
                    return Ok(RayOutcome::Ambiguous);
                };
                delta = next;
                continue;
            }
            return Ok(RayOutcome::Ambiguous);
        }
        if splits >= MAX_CURVE_SPLITS {
            return Ok(RayOutcome::Ambiguous);
        }
        splits += 1;
        let Some((left, right)) = split_ivl_bezier(&piece) else {
            return Ok(RayOutcome::Ambiguous);
        };
        stack.push(right);
        stack.push(left);
    }
    Ok(RayOutcome::Exact(delta))
}

/// Widened 2D bounding box `(bu, bv)` and widened start/end `v` intervals `(sv, ev)` for a
/// homogeneous 2D interval Bézier piece `[hu, hv, hw]`.
fn bez2_widened_bounds(piece: &[[Ivl; 3]], pad_u: f64, pad_v: f64) -> Option<(Ivl, Ivl, Ivl, Ivl)> {
    let eval_pt = |[hu, hv, hw]: [Ivl; 3]| -> Option<(Ivl, Ivl)> {
        if !(hw.lo > 0.0 && hw.is_finite()) {
            return None;
        }
        let u = widen_ivl(hu.div_ulp(hw), pad_u)?;
        let v = widen_ivl(hv.div_ulp(hw), pad_v)?;
        Some((u, v))
    };
    let (u0, v0) = eval_pt(*piece.first()?)?;
    let (_, vn) = eval_pt(*piece.last()?)?;
    let (mut bu, mut bv) = (u0, v0);
    for &cp in piece.iter().skip(1) {
        let (u, v) = eval_pt(cp)?;
        bu = bu.hull(u);
        bv = bv.hull(v);
    }
    Some((bu, bv, v0, vn))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::api_brep::{boolean_difference, boolean_union};
    use crate::primitive::api_primitives::{create_box, create_cylinder};
    use crate::query::api_queries::face_bounding_box;
    use crate::topology::brep::p1 as brep_p1;

    /// On a planar face with a square inner hole (from a pad joined onto a plate), a point
    /// projecting into the hole is certified outside the face and bounded by its exact distance
    /// to the hole's rim; a point projecting onto the face returns `None`.
    #[test]
    fn trimmed_planar_face_certifies_distance_through_inner_hole_and_outer_trim() {
        let mut k = Kernel::default();
        let plate = create_box(&mut k, Point3::ZERO, 30.0, 40.0, 5.0).unwrap();
        let pad = create_box(&mut k, Point3::new(10.0, 15.0, 5.0), 8.0, 10.0, 3.0).unwrap();
        let b = boolean_union(&mut k, plate, pad).unwrap();
        let plate_top = brep_p1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let bx = face_bounding_box(&k, &b, f, true).unwrap();
                (bx.min().z - 5.0).abs() < 1e-6 && (bx.max().z - 5.0).abs() < 1e-6
            })
            .unwrap();
        // Inside the pad's footprint (hole in plate_top): nearest rim edge is x=10 or x=18 (4.0).
        let in_hole = Point3::new(14.0, 20.0, 5.0);
        let d = trimmed_planar_face_distance_lower_bound(&k, &b, plate_top, in_hole, 3.5)
            .unwrap()
            .expect("point inside inner hole must be certified outside plate_top");
        assert!(d > 3.99 && d <= 4.0, "expected ~4.0, got {d}");
        // On the plate's top face itself: must NOT certify outside.
        let on_plate = Point3::new(5.0, 5.0, 5.5);
        assert_eq!(
            trimmed_planar_face_distance_lower_bound(&k, &b, plate_top, on_plate, 3.5).unwrap(),
            None
        );
    }

    /// On a planar face with a circular through-hole, a point projecting inside the circle is
    /// certified outside the face and bounded by its distance to the circular rim.
    #[test]
    fn trimmed_planar_face_certifies_distance_through_circular_hole() {
        let mut k = Kernel::default();
        let plate = create_box(&mut k, Point3::ZERO, 30.0, 30.0, 5.0).unwrap();
        let hole = create_cylinder(&mut k, Point3::new(15.0, 15.0, -1.0), 4.0, 10.0).unwrap();
        let b = boolean_difference(&mut k, plate, hole).unwrap();
        let plate_top = brep_p1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let bx = face_bounding_box(&k, &b, f, true).unwrap();
                (bx.min().z - 5.0).abs() < 1e-6 && (bx.max().z - 5.0).abs() < 1e-6
            })
            .unwrap();
        let centre = Point3::new(15.0, 15.0, 5.0);
        let d = trimmed_planar_face_distance_lower_bound(&k, &b, plate_top, centre, 3.5)
            .unwrap()
            .expect("centre of circular hole must be certified outside plate_top");
        assert!(d > 3.5 && d <= 4.0, "expected (3.5, 4.0], got {d}");
    }

    /// On a planar face whose outer loop is trimmed to `[0, 30] x [6, 40]` while its stored
    /// `uv_domain` still covers `[0, 30] x [0, 40]` (as after boolean union of an edge pad onto
    /// an extruded plate), `face_distance_lower_bound` still certifies the distance to `y = 6`.
    #[test]
    fn trimmed_planar_face_certifies_distance_outside_trimmed_outer_loop() {
        let mut k = Kernel::default();
        let plate = create_box(&mut k, Point3::ZERO, 30.0, 40.0, 5.0).unwrap();
        let pad = create_box(&mut k, Point3::new(0.0, 0.0, 5.0), 30.0, 6.0, 3.0).unwrap();
        let mut b = boolean_union(&mut k, plate, pad).unwrap();
        let plate_top = brep_p1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let bx = face_bounding_box(&k, &b, f, true).unwrap();
                (bx.min().z - 5.0).abs() < 1e-6 && (bx.max().z - 5.0).abs() < 1e-6
            })
            .unwrap();
        // Widen uv_domain to the plane's full natural domain (matching an extruded plate top).
        let full = b
            .face(plate_top)
            .unwrap()
            .surface
            .as_ref()
            .unwrap()
            .natural_uv_domain_with_nurb(&k)
            .unwrap();
        b.face_mut(plate_top).unwrap().uv_domain = full;
        let under_pad = Point3::new(15.0, 3.0, 5.0);
        let d = face_distance_lower_bound(&k, &b, plate_top, under_pad, 2.5).unwrap();
        assert!(d > 2.99 && d <= 3.0, "expected ~3.0, got {d}");
    }

    /// Trimmed-planar boundary proof observes cancellation even when all edges are straight lines.
    #[test]
    fn trimmed_planar_face_observes_cancellation_on_line_loops() {
        let mut k = Kernel::default();
        let plate = create_box(&mut k, Point3::ZERO, 30.0, 40.0, 5.0).unwrap();
        let pad = create_box(&mut k, Point3::new(10.0, 15.0, 5.0), 8.0, 10.0, 3.0).unwrap();
        let b = boolean_union(&mut k, plate, pad).unwrap();
        let plate_top = brep_p1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let bx = face_bounding_box(&k, &b, f, true).unwrap();
                (bx.min().z - 5.0).abs() < 1e-6 && (bx.max().z - 5.0).abs() < 1e-6
            })
            .unwrap();
        let cancel = crate::kernel::CancelToken::new();
        cancel.cancel();
        k.set_cancel_token(cancel);
        let err = trimmed_planar_face_distance_lower_bound(
            &k,
            &b,
            plate_top,
            Point3::new(14.0, 20.0, 5.0),
            3.5,
        )
        .unwrap_err();
        assert!(err.is_cancelled(), "expected Cancelled, got {err:?}");
    }

    /// Small rational weights amplify the certified Euclidean rounding pad, and weights too small
    /// to certify positivity under `quotient_error` are refused (`Ok(None)`).
    #[test]
    fn nurb_to_bezier_segs_accounts_for_rational_weight_conditioning() {
        use crate::nurbs::crv_basic::Curve;
        use crate::nurbs::math::CPoint;

        let make_curve = |w_mid: f64| {
            let cpts = vec![
                CPoint::new(0.0, 0.0, 0.0, 1.0),
                CPoint::new(5.0 * w_mid, 5.0 * w_mid, 0.0, w_mid),
                CPoint::new(10.0, 0.0, 0.0, 1.0),
            ];
            let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
            Curve::new(cpts, 2, knots).unwrap()
        };
        let unit = nurb_to_bezier_segs(&make_curve(1.0), 0.0, 1.0, OrientType::Same, 0.0, None)
            .unwrap()
            .expect("unit weights certified");
        let small = nurb_to_bezier_segs(&make_curve(1e-3), 0.0, 1.0, OrientType::Same, 0.0, None)
            .unwrap()
            .expect("small positive weight certified");
        assert!(
            small[0].pad > unit[0].pad * 100.0,
            "small weight pad ({}) should scale with 1/w_min relative to unit pad ({})",
            small[0].pad,
            unit[0].pad
        );
        let tiny =
            nurb_to_bezier_segs(&make_curve(1e-18), 0.0, 1.0, OrientType::Same, 0.0, None).unwrap();
        assert!(
            tiny.is_none(),
            "weight smaller than homogeneous rounding error must not be certified"
        );
    }
}
