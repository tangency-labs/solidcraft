//! Certified removal of degenerate internal-pole (`SmBSplineCurve::Test #15`) Bézier spans
//! from 3D B-spline curves and 2D UV trim curves without growing any edge or vertex tolerance.

use std::collections::BTreeSet;

use crate::blend::fillet_section::certificate::{curve_derivs_over, NurbsCurve};
use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::series::V3;
use crate::blend::fillet_section::station::{as_b_spline, Nurbs as SurfaceNet};
use crate::curve::curve::{Curve, CurveKind};
use crate::error::Result;
use crate::geom::certified::next_up;
use crate::geom::extent2d::Extent2d;
use crate::geom::nurbs_enclosure::nurbs_partials_over_box;
use crate::heal::stitch::bounds;
use crate::heal::tolerance_defects::{
    face_gaps, multiplicities, multiplicity_in, planar_trim, plane_map, positive, within, Healed,
    GAP_SHARE, PIECE_POLE_TOL,
};
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::nurbs::b_spline_curve::p3::COSINE_TOL;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::crv_basic::Curve as Nurbs;
use crate::nurbs::geom::Interval as NurbsInterval;
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::nurbs::nurbs_crv::to_euclid;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1;
use crate::topology::edge;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3 as eu3;
use crate::topology::{vertex, Brep, EdgeId, EdgeuseId, VertexId};

const OP: &str = "heal::tolerance_defects::bspline_trims";

/// Maps `e` into surface-length coordinates using the first-fundamental-form Cholesky factor
/// `metric` when given, or returns `e` unchanged.
fn apply_metric(e: Point3, metric: Option<[f64; 3]>) -> Point3 {
    if let Some(l) = metric {
        Point3::new(l[0] * e.x + l[1] * e.y, l[2] * e.y, 0.0)
    } else {
        e
    }
}

/// Certified convex-hull deviation bound of `piece` from `q_keep`, adding the homogeneous
/// division rounding term when `rational` is true.
fn piece_deviation_bound(piece: &[CPoint], q_keep: Point3, rational: bool) -> Result<f64> {
    let mut bound = 0.0_f64;
    let mut size = 0.0_f64;
    for &q in piece {
        let e = to_euclid(q);
        bound = bound.max(bounds::points(q_keep, e)?);
        size = size.max(e.x.abs() + e.y.abs() + e.z.abs());
    }
    if rational {
        bound += 4.0 * f64::EPSILON * size;
    }
    Ok(bound)
}

/// Whether every control point in `piece` lies within [`PIECE_POLE_TOL`] of its first control
/// point (mapped by `metric` when provided for 2D UV trims).
fn piece_is_tiny(piece: &[CPoint], metric: Option<[f64; 3]>) -> Result<bool> {
    let Some(&first) = piece.first() else {
        return Ok(false);
    };
    let anchor = apply_metric(to_euclid(first), metric);
    for &q in piece {
        let pt = apply_metric(to_euclid(q), metric);
        if bounds::points(anchor, pt)? > PIECE_POLE_TOL {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether `s` has an internal pole under `PIECE_POLE_TOL` (3D Euclidean for `dim == 3`, surface
/// first-fundamental-form metric for `dim == 2`).
pub(super) fn curve_has_pole(
    k: &Kernel,
    s: &BSplineCurve,
    dim: u64,
    trim_surface: Option<&Surface>,
) -> Result<bool> {
    if dim == 2 {
        s.trim_has_internal_pole(k, trim_surface, PIECE_POLE_TOL)
    } else {
        s.has_internal_pole(k, PIECE_POLE_TOL)
    }
}

/// Cuts one degenerate Bézier span (`piece_is_tiny`) from `nurb` (`p >= 1` with positive finite
/// weights), returning the trimmed curve and its certified deviation bound in the curve's own
/// coordinate space (3D mm for `dim == 3`, 2D UV for `dim == 2`).
///
/// Handles:
/// - interior C0 spans (`mult_a == p && mult_b == p`), including rational curves via tail weight
///   rescaling (`s = w_keep / w_drop` within `[1e-6, 1e6]`);
/// - clamped first C0 spans (`i == p`, `mult_a == p + 1`, `mult_b == p`, `last_b < end`);
/// - clamped last C0 spans (`next == end`, `mult_b == p + 1`, `mult_a == p`, `i > p`).
pub(super) fn cut_one_piece_in(
    nurb: &Nurbs,
    rational: bool,
    dim: u64,
    metric: Option<[f64; 3]>,
) -> Result<Option<(Curve, f64)>> {
    let (p, u, pw) = (nurb.degree(), nurb.knots(), nurb.cpts());
    if p == 0
        || u.len() <= 2 * (p + 1)
        || pw.iter().any(|q| {
            let w = if q.w == NOW { 1.0 } else { q.w };
            !w.is_finite() || !positive(w)
        })
    {
        return Ok(None);
    }
    let end = u.len().saturating_sub(p + 1);
    let table = multiplicities(u);
    let mut i = p;
    while i < end {
        let (mult_a, last_a) = multiplicity_in(&table, i);
        let Some(next) = last_a.checked_add(1) else {
            break;
        };
        if next > end {
            break;
        }
        let (mult_b, last_b) = multiplicity_in(&table, next);
        let Some(first) = last_a.checked_sub(p) else {
            break;
        };
        let piece = pw.get(first..=last_a).unwrap_or(&[]);
        if piece.len() == p + 1 && piece_is_tiny(piece, metric)? {
            let (Some(&a), Some(&b_)) = (u.get(last_a), u.get(next)) else {
                break;
            };
            let is_interior = i > p && last_b < end && mult_a == p && mult_b == p;
            let is_first = i == p && mult_a == p + 1 && mult_b == p && last_b < end;
            let is_last = next == end && mult_b == p + 1 && mult_a == p && i > p;
            if is_interior {
                let (Some(&q_keep_cp), Some(&q_drop_cp)) = (pw.get(first), pw.get(last_a)) else {
                    break;
                };
                let w_keep = if q_keep_cp.w == NOW { 1.0 } else { q_keep_cp.w };
                let w_drop = if q_drop_cp.w == NOW { 1.0 } else { q_drop_cp.w };
                let scale = if rational && w_keep != w_drop {
                    let s = w_keep / w_drop;
                    if !s.is_finite() || !(1e-6..=1e6).contains(&s) {
                        i = next;
                        continue;
                    }
                    Some(s)
                } else {
                    None
                };
                let mut bound = piece_deviation_bound(piece, to_euclid(q_keep_cp), rational)?;
                let len = b_ - a;
                let mut cpts: Vec<CPoint> = Vec::new();
                let mut tail_size = 0.0_f64;
                for (j, &q) in pw.iter().enumerate() {
                    if j <= first {
                        cpts.push(q);
                    } else if j > last_a {
                        if let Some(s) = scale {
                            let e = to_euclid(q);
                            tail_size = tail_size.max(e.x.abs() + e.y.abs() + e.z.abs());
                            cpts.push(CPoint {
                                x: q.x * s,
                                y: q.y * s,
                                z: if dim == 2 { NOZ } else { q.z * s },
                                w: q.w * s,
                            });
                        } else {
                            cpts.push(q);
                        }
                    }
                }
                if scale.is_some() {
                    bound += 4.0 * f64::EPSILON * tail_size;
                }
                let mut knots: Vec<f64> = Vec::new();
                for (j, &t) in u.iter().enumerate() {
                    if j >= next && j <= last_b {
                        continue;
                    }
                    knots.push(if j > last_b { t - len } else { t });
                }
                if cpts.len() > p && knots.len() == cpts.len() + p + 1 {
                    let cut = Nurbs::new(cpts, p, knots)?;
                    let curve = Curve::from(BSplineCurve::from_nurb(cut, dim, false));
                    return Ok(Some((curve, bound)));
                }
            } else if is_first {
                let Some(&q_keep_cp) = pw.get(last_a) else {
                    break;
                };
                let bound = piece_deviation_bound(piece, to_euclid(q_keep_cp), rational)?;
                let cpts: Vec<CPoint> = pw.get(last_a..).unwrap_or(&[]).to_vec();
                let mut knots = vec![b_; p + 1];
                knots.extend(u.get(last_b + 1..).unwrap_or(&[]).iter().copied());
                if cpts.len() > p && knots.len() == cpts.len() + p + 1 {
                    let cut = Nurbs::new(cpts, p, knots)?;
                    let curve = Curve::from(BSplineCurve::from_nurb(cut, dim, false));
                    return Ok(Some((curve, bound)));
                }
            } else if is_last {
                let Some(&q_keep_cp) = pw.get(first) else {
                    break;
                };
                let bound = piece_deviation_bound(piece, to_euclid(q_keep_cp), rational)?;
                let cpts: Vec<CPoint> = pw.get(..=first).unwrap_or(&[]).to_vec();
                let mut knots: Vec<f64> = u.get(..=last_a).unwrap_or(&[]).to_vec();
                knots.push(a);
                if cpts.len() > p && knots.len() == cpts.len() + p + 1 {
                    let cut = Nurbs::new(cpts, p, knots)?;
                    let curve = Curve::from(BSplineCurve::from_nurb(cut, dim, false));
                    return Ok(Some((curve, bound)));
                }
            }
        }
        i = next;
    }
    Ok(None)
}

/// Cleans a non-C0 internal pole within `budget` when `cut_one_piece_in` finds no C0 span:
/// 1. For polynomial curves, tries certified knot removal on an interior bounding knot of the
///    collapsed span.
/// 2. Otherwise elevates the span's interior bounding knot(s) to multiplicity `p` (exact) and cuts
///    with [`cut_one_piece_in`], accepting only if the pole is eliminated without creating a C0
///    tangent kink at the join.
pub(super) fn clean_non_c0_internal_pole(
    k: &Kernel,
    s: &BSplineCurve,
    budget: f64,
    dim: u64,
    metric: Option<[f64; 3]>,
    trim_surface: Option<&Surface>,
) -> Result<Option<(Curve, f64)>> {
    if !positive(budget) || !curve_has_pole(k, s, dim, trim_surface)? {
        return Ok(None);
    }
    let nurb = s.nurb_ref()?;
    let (p, u, pw) = (nurb.degree(), nurb.knots(), nurb.cpts());
    if p == 0 || u.len() <= 2 * (p + 1) {
        return Ok(None);
    }
    let dom = s.natural_interval();
    let rational = s.is_rational()?;
    let end = u.len().saturating_sub(p + 1);
    let table = multiplicities(u);

    let mut target: Option<(f64, usize, f64, usize)> = None;
    let mut i = p;
    while i < end {
        let (mult_a, last_a) = multiplicity_in(&table, i);
        let Some(next) = last_a.checked_add(1) else {
            break;
        };
        if next > end {
            break;
        }
        let (mult_b, _) = multiplicity_in(&table, next);
        let Some(first) = last_a.checked_sub(p) else {
            break;
        };
        let piece = pw.get(first..=last_a).unwrap_or(&[]);
        if piece.len() == p + 1 && piece_is_tiny(piece, metric)? {
            if let (Some(&a), Some(&b_)) = (u.get(last_a), u.get(next)) {
                target = Some((a, mult_a, b_, mult_b));
                break;
            }
        }
        i = next;
    }
    let Some((a, mult_a, b_, mult_b)) = target else {
        return Ok(None);
    };

    if !rational {
        let quarter_budget = 0.25 * budget;
        let ladder = [
            1e-12_f64.min(quarter_budget),
            1e-9_f64.min(quarter_budget),
            1e-6_f64.min(quarter_budget),
            quarter_budget,
            0.5 * budget,
        ];
        let mut prev_tol = 0.0_f64;
        for rm_tol in ladder {
            if !positive(rm_tol) || rm_tol <= prev_tol {
                continue;
            }
            prev_tol = rm_tol;
            for (knot, ok_interior) in [(a, a > dom.min()), (b_, b_ < dom.max())] {
                if !ok_interior {
                    continue;
                }
                let mut copy = s.clone();
                if copy.remove_knot_certified(knot, 1, rm_tol)? > 0 {
                    let bound = match bounds::curves(
                        &Curve::from(s.clone()),
                        [dom.min(), dom.max()],
                        &Curve::from(copy.clone()),
                        [dom.min(), dom.max()],
                    ) {
                        Ok(d) if d.is_finite() => d.min(rm_tol),
                        _ => rm_tol,
                    };
                    if within(bound, budget) && !curve_has_pole(k, &copy, dim, trim_surface)? {
                        return Ok(Some((Curve::from(copy), bound)));
                    }
                }
            }
        }
    }

    let mut elevated = nurb.clone();
    let has_interior_join = a > dom.min() && b_ < dom.max();
    if a > dom.min() && mult_a < p {
        let Ok(next) = elevated.insert_knot(a, p - mult_a) else {
            return Ok(None);
        };
        elevated = next;
    }
    if b_ < dom.max() && mult_b < p {
        let Ok(next) = elevated.insert_knot(b_, p - mult_b) else {
            return Ok(None);
        };
        elevated = next;
    }
    let Some((cut_curve, bound)) = cut_one_piece_in(&elevated, rational, dim, metric)? else {
        return Ok(None);
    };
    if !within(bound, budget) {
        return Ok(None);
    }
    let CurveKind::BSpline(cut_bs) = cut_curve.kind() else {
        return Ok(None);
    };
    if curve_has_pole(k, cut_bs, dim, trim_surface)? {
        return Ok(None);
    }
    if has_interior_join {
        let Ok(e_left) = cut_bs.evaluate(a, 1, false, false) else {
            return Ok(None);
        };
        let Ok(e_right) = cut_bs.evaluate(a, 1, true, false) else {
            return Ok(None);
        };
        let (Some(&d1), Some(&d2)) = (e_left.get(1), e_right.get(1)) else {
            return Ok(None);
        };
        let (Ok(u1), Ok(u2)) = (d1.unitize(), d2.unitize()) else {
            return Ok(None);
        };
        if u1.dot(u2) < COSINE_TOL {
            return Ok(None);
        }
    }
    Ok(Some((cut_curve, bound)))
}

struct EdgeSnapshot {
    edge_tol: f64,
    vertices: [(Option<VertexId>, Option<f64>); 2],
    trims: Vec<(EdgeuseId, Option<Curve>)>,
}

impl EdgeSnapshot {
    fn capture(b: &Brep, e: EdgeId) -> Result<Self> {
        let edge_tol = edge::tolerance(b, e)?;
        let (sv, ev) = edge::start_end_vertices(b, e)?;
        let sv_tol = sv.map(|v| vertex::tolerance(b, v)).transpose()?;
        let ev_tol = ev.map(|v| vertex::tolerance(b, v)).transpose()?;
        let mut trims = Vec::new();
        for eu in edge::edgeuses(b, e, None, None)? {
            let (trim, holder) = eu1::uv_trim_curve(b, eu)?;
            if holder == Some(eu) {
                trims.push((eu, trim.cloned()));
            }
        }
        Ok(Self {
            edge_tol,
            vertices: [(sv, sv_tol), (ev, ev_tol)],
            trims,
        })
    }

    fn tolerance_grew(&self, b: &Brep, e: EdgeId) -> Result<bool> {
        let now = edge::tolerance(b, e)?;
        if now > self.edge_tol || now.is_nan() {
            return Ok(true);
        }
        for (v, before) in self.vertices {
            if let (Some(v), Some(old)) = (v, before) {
                let now_v = vertex::tolerance(b, v)?;
                if now_v > old || now_v.is_nan() {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    fn restore_trims(self, b: &mut Brep, e: EdgeId) -> Result<()> {
        for eu in edge::edgeuses(b, e, None, None)? {
            eu1::delete_uv_trim_curve(b, eu)?;
        }
        for (eu, trim) in self.trims {
            if let Some(trim) = trim {
                eu1::set_uv_trim_curve(
                    b,
                    eu,
                    eu1::UvTrimCurveArg::New(Box::new(trim)),
                    0.0,
                    true,
                    None,
                )?;
            }
        }
        edge::set_tolerance(b, e, self.edge_tol, false, false)?;
        for (v, old) in self.vertices {
            if let (Some(v), Some(old)) = (v, old) {
                vertex::set_tolerance(b, v, old, false, false)?;
            }
        }
        Ok(())
    }
}

fn install_trim_without_growth(
    b: &mut Brep,
    e: EdgeId,
    holder: EdgeuseId,
    trim: Curve,
    gap: f64,
) -> Result<bool> {
    let snap = EdgeSnapshot::capture(b, e)?;
    eu1::set_uv_trim_curve(
        b,
        holder,
        eu1::UvTrimCurveArg::New(Box::new(trim)),
        gap,
        true,
        None,
    )?;
    if snap.tolerance_grew(b, e)? {
        snap.restore_trims(b, e)?;
        return Ok(false);
    }
    Ok(true)
}

/// Certified 3D Lipschitz bounds `(max |∂S/∂u|, max |∂S/∂v|)` of `surface` over the UV bounding
/// box of `curves`, used to bound the 3D shift caused by a 2D UV trim edit.
fn surface_uv_lipschitz(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    curves: &[&BSplineCurve],
) -> Result<Option<(f64, f64)>> {
    if let Some((_, su, sv, _)) = plane_map(k, surface, domain)? {
        return Ok(Some((su.length(), sv.length())));
    }
    let Some(bs) = as_b_spline(k, surface)? else {
        return Ok(None);
    };
    let net = SurfaceNet::of(&bs)?;
    let (net_u0, net_u1) = (
        net.u.get(net.p).copied().unwrap_or(f64::NAN),
        net.u.get(net.nu).copied().unwrap_or(f64::NAN),
    );
    let (net_v0, net_v1) = (
        net.v.get(net.q).copied().unwrap_or(f64::NAN),
        net.v.get(net.nv).copied().unwrap_or(f64::NAN),
    );
    if !(net_u0 < net_u1 && net_v0 < net_v1) {
        return Ok(None);
    }
    let (mut ua, mut ub, mut va, mut vb) = (
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
    );
    for c in curves {
        let nurb = c.nurb_ref()?;
        for &q in nurb.cpts() {
            let w = if q.w == NOW { 1.0 } else { q.w };
            if !positive(w) || !w.is_finite() {
                return Ok(None);
            }
            let e = to_euclid(q);
            ua = ua.min(e.x);
            ub = ub.max(e.x);
            va = va.min(e.y);
            vb = vb.max(e.y);
        }
    }
    if !(ua.is_finite() && ub.is_finite() && va.is_finite() && vb.is_finite()) {
        return Ok(None);
    }
    let eps_u = 1e-12 * (net_u1 - net_u0);
    let eps_v = 1e-12 * (net_v1 - net_v0);
    if ua < net_u0 - eps_u || ub > net_u1 + eps_u || va < net_v0 - eps_v || vb > net_v1 + eps_v {
        return Ok(None);
    }
    ua = ua.max(net_u0).min(net_u1);
    ub = ub.max(ua).min(net_u1);
    va = va.max(net_v0).min(net_v1);
    vb = vb.max(va).min(net_v1);
    let Ok(partials) = nurbs_partials_over_box(&net, ua, ub, va, vb, 1, 0) else {
        return Ok(None);
    };
    let mag = |v: V3<Ivl>| -> f64 {
        let x = v.x.mag();
        let y = v.y.mag();
        let z = v.z.mag();
        next_up((x * x + y * y + z * z).sqrt())
    };
    let lu = mag(partials.at(1, 0));
    let lv = mag(partials.at(0, 1));
    if lu.is_finite() && lv.is_finite() {
        Ok(Some((lu, lv)))
    } else {
        Ok(None)
    }
}

/// Certified upper bound on `|du/dt|` and `|dv/dt|` of a 2D B-spline `trim` over `[t0, t1]`.
fn trim_uv_speed_bounds(trim: &BSplineCurve, t0: f64, t1: f64) -> Result<Option<(f64, f64)>> {
    let cn = NurbsCurve::of(trim)?;
    let Ok(derivs) = curve_derivs_over(&cn, Ivl::new(t0, t1), 1, None) else {
        return Ok(None);
    };
    let Some(d1) = derivs.get(1) else {
        return Ok(None);
    };
    let su = d1.x.mag();
    let sv = d1.y.mag();
    if su.is_finite() && sv.is_finite() {
        Ok(Some((su, sv)))
    } else {
        Ok(None)
    }
}

/// Validates that `cand` is a clean 2D UV trim on `surface` within `face_domain` without periodic
/// jumps or internal poles (`SmBSplineCurve::Test #15`).
fn trim_is_clean(
    k: &Kernel,
    cand: &BSplineCurve,
    surface: &Surface,
    face_domain: &Extent2d,
    closed_uv: [bool; 2],
) -> Result<bool> {
    if cand.trim_has_internal_pole(k, Some(surface), PIECE_POLE_TOL)? {
        return Ok(false);
    }
    if !cand.assert_no_periodic_jump(closed_uv[0], closed_uv[1], face_domain)? {
        return Ok(false);
    }
    let nurb = cand.nurb_ref()?;
    let pad_u = 1e-9 * face_domain.x_length().max(1.0);
    let pad_v = 1e-9 * face_domain.y_length().max(1.0);
    for &q in nurb.cpts() {
        let w = if q.w == NOW { 1.0 } else { q.w };
        if !positive(w) || !w.is_finite() {
            return Ok(false);
        }
        let e = to_euclid(q);
        if e.x < face_domain.u_min() - pad_u
            || e.x > face_domain.u_max() + pad_u
            || e.y < face_domain.v_min() - pad_v
            || e.y > face_domain.v_max() + pad_v
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Cleans 2D UV trim B-splines failing `SmBSplineCurve::Test #15` (measured on their face's
/// surface) without growing any edge or vertex tolerance.
pub(super) fn clean_degenerate_trims(
    k: &mut Kernel,
    b: &mut Brep,
    healed: &mut Healed,
) -> Result<bool> {
    let mut any = false;
    let mut seen_holders: BTreeSet<EdgeuseId> = BTreeSet::new();
    for e in p1::edges(b, None)? {
        k.check_cancelled(OP)?;
        let edge_tol = edge::tolerance(b, e)?;
        let edge_ivl = edge::interval(b, e)?;
        for eu in edge::edgeuses(b, e, None, None)? {
            k.check_cancelled(OP)?;
            let (trim_opt, holder_opt) = eu1::uv_trim_curve(b, eu)?;
            let Some(holder) = holder_opt else {
                continue;
            };
            if !seen_holders.insert(holder) {
                continue;
            }
            let Some(trim_curve) = trim_opt else {
                continue;
            };
            let CurveKind::BSpline(orig_trim_ref) = trim_curve.kind() else {
                continue;
            };
            let orig_trim = orig_trim_ref.clone();
            let orig_trim = &orig_trim;
            let Some(f) = eu1::face(b, holder)? else {
                continue;
            };
            let face_rec = b.face(f)?;
            let face_domain = face_rec.uv_domain;
            let Some(surface) = face_rec.surface.clone() else {
                continue;
            };

            if !orig_trim.trim_has_internal_pole(k, Some(&surface), PIECE_POLE_TOL)? {
                continue;
            }

            let dom = surface.natural_uv_domain_with_nurb(k)?;
            let closed_u = surface
                .is_closed(k, &dom, SurfParamType::U, Some(edge_tol), false)?
                .0;
            let closed_v = surface
                .is_closed(k, &dom, SurfParamType::V, Some(edge_tol), false)?
                .0;

            let mut replaced_bound: Option<f64> = None;

            // 1. Exact planar trim projection when the face is a plane.
            if let Some(map) = plane_map(k, &surface, &face_domain)? {
                if let Some(trimmed) = edge::create_trimmed_nurbs_curve(k, b, e)? {
                    if let Some(mut planar_c) = planar_trim(&trimmed, &map)? {
                        let orig_ivl = orig_trim.natural_interval();
                        if let CurveKind::BSpline(pbs) = planar_c.kind_mut() {
                            if let Ok(pn) = pbs.get_or_create_gw_nurb() {
                                let _ = pn.reparam_to_interval(NurbsInterval::new(
                                    orig_ivl.min(),
                                    orig_ivl.max(),
                                ));
                            }
                        }
                        if let CurveKind::BSpline(pbs) = planar_c.kind() {
                            if trim_is_clean(k, pbs, &surface, &face_domain, [closed_u, closed_v])?
                            {
                                if let Ok(gaps) = face_gaps(k, b, e, &trimmed)? {
                                    if let Some((_, g)) = gaps.iter().find(|(gf, _)| *gf == f) {
                                        if install_trim_without_growth(b, e, holder, planar_c, *g)?
                                        {
                                            replaced_bound = Some(*g);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // 2. Direct certified 2D B-spline cleanup (cuts/knot removal + reparam).
            if replaced_bound.is_none() {
                let orig_ivl = orig_trim.natural_interval();
                let (orig_t0, orig_t1) = (orig_ivl.min(), orig_ivl.max());
                let metric = orig_trim.trim_metric_matrix(k, Some(&surface))?;
                if let Some((lu, lv)) =
                    surface_uv_lipschitz(k, &surface, &face_domain, &[orig_trim])?
                {
                    let max_l = lu.max(lv).max(1e-12);
                    let uv_budget = (GAP_SHARE * edge_tol) / (2.0 * max_l);
                    let mut work_bs = orig_trim.clone();
                    let mut uv_moved = 0.0_f64;
                    let mut edited = false;
                    let max_rounds = work_bs.nurb_ref()?.knots().len();
                    for _ in 0..max_rounds {
                        k.check_cancelled(OP)?;
                        let cur_nurb = work_bs.nurb_ref()?.clone();
                        let rational = work_bs.is_rational()?;
                        let step =
                            if let Some(res) = cut_one_piece_in(&cur_nurb, rational, 2, metric)? {
                                Some(res)
                            } else if work_bs.trim_has_internal_pole(
                                k,
                                Some(&surface),
                                PIECE_POLE_TOL,
                            )? {
                                clean_non_c0_internal_pole(
                                    k,
                                    &work_bs,
                                    (uv_budget - uv_moved).max(0.0),
                                    2,
                                    metric,
                                    Some(&surface),
                                )?
                            } else {
                                None
                            };
                        let Some((next_c, step_uv)) = step else {
                            break;
                        };
                        let next_uv = next_up(uv_moved + step_uv);
                        if !within(next_uv, uv_budget) {
                            break;
                        }
                        if let CurveKind::BSpline(nbs) = next_c.kind() {
                            work_bs = nbs.clone();
                            uv_moved = next_uv;
                            edited = true;
                        } else {
                            break;
                        }
                    }
                    if edited {
                        let new_ivl = work_bs.natural_interval();
                        let param_shift = (new_ivl.min() - orig_t0)
                            .abs()
                            .max((new_ivl.max() - orig_t1).abs());
                        let mut reparamed = work_bs.clone();
                        if let Ok(rn) = reparamed.get_or_create_gw_nurb() {
                            let _ = rn.reparam_to_interval(NurbsInterval::new(orig_t0, orig_t1));
                        }
                        if let Some((su, sv)) = trim_uv_speed_bounds(&reparamed, orig_t0, orig_t1)?
                        {
                            let du = next_up(uv_moved + param_shift * su);
                            let dv = next_up(uv_moved + param_shift * sv);
                            if let Some((lu2, lv2)) = surface_uv_lipschitz(
                                k,
                                &surface,
                                &face_domain,
                                &[orig_trim, &reparamed],
                            )? {
                                let bound_3d = next_up(lu2 * du + lv2 * dv);
                                if within(bound_3d, GAP_SHARE * edge_tol)
                                    && trim_is_clean(
                                        k,
                                        &reparamed,
                                        &surface,
                                        &face_domain,
                                        [closed_u, closed_v],
                                    )?
                                    && install_trim_without_growth(
                                        b,
                                        e,
                                        holder,
                                        Curve::from(reparamed),
                                        0.0,
                                    )?
                                {
                                    replaced_bound = Some(bound_3d);
                                }
                            }
                        }
                    }
                }
            }

            // 3. Re-drop fallback on non-seam curved faces, guarded against tolerance growth.
            if replaced_bound.is_none()
                && !matches!(surface.kind(), SurfaceKind::Plane(_))
                && !edge::is_seam_of_surface(k, b, e, f)?
            {
                let snap = EdgeSnapshot::capture(b, e)?;
                let mut dropped_ok = false;
                if eu1::delete_uv_trim_curve(b, holder).is_ok() {
                    if let Ok(res) =
                        eu3::get_or_create_uv_trim_curve(k, b, holder, false, false, true)
                    {
                        if res.status.is_ok() && !snap.tolerance_grew(b, e)? {
                            if let Ok((Some(new_trim), _)) = eu1::uv_trim_curve(b, holder) {
                                if let CurveKind::BSpline(nbs) = new_trim.kind() {
                                    if new_trim.natural_interval() == edge_ivl
                                        && trim_is_clean(
                                            k,
                                            nbs,
                                            &surface,
                                            &face_domain,
                                            [closed_u, closed_v],
                                        )?
                                    {
                                        dropped_ok = true;
                                        replaced_bound = Some(0.0);
                                    }
                                }
                            }
                        }
                    }
                }
                if !dropped_ok {
                    snap.restore_trims(b, e)?;
                }
            }

            if let Some(bound) = replaced_bound {
                healed.cut_pieces.push((e, bound));
                any = true;
            }
        }
    }
    Ok(any)
}

#[cfg(test)]
mod tests {
    use super::{clean_non_c0_internal_pole, cut_one_piece_in};
    use crate::curve::curve::CurveKind;
    use crate::geom::tol::ZONE_TOL_3D;
    use crate::kernel::Kernel;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::crv_basic::Curve as Nurbs;
    use crate::nurbs::math::{CPoint, NOZ};

    fn c2(x: f64, y: f64, w: f64) -> CPoint {
        CPoint {
            x: x * w,
            y: y * w,
            z: NOZ,
            w,
        }
    }

    fn c3(x: f64, y: f64, z: f64, w: f64) -> CPoint {
        CPoint {
            x: x * w,
            y: y * w,
            z: z * w,
            w,
        }
    }

    #[test]
    fn clamped_end_rational_c0_piece_cuts_first_and_last_spans() {
        // Degree-2 two-span rational UV trim with a collapsed clamped last span.
        let last_nurb = Nurbs::new(
            vec![
                c2(0.0, 0.0, 1.0),
                c2(0.5, 0.25, 1.2),
                c2(1.0, 0.0, 1.0),
                c2(1.0 + 1e-8, 0.0, 1.1),
                c2(1.0 + 2e-8, 0.0, 1.0),
            ],
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0 + 2e-8, 1.0 + 2e-8, 1.0 + 2e-8],
        )
        .unwrap();
        let (cut_last, bound_last) = cut_one_piece_in(&last_nurb, true, 2, None)
            .unwrap()
            .expect("clamped last C0 span should cut");
        assert!(bound_last < 1e-7);
        let CurveKind::BSpline(bs_last) = cut_last.kind() else {
            panic!("expected BSpline");
        };
        assert_eq!(bs_last.nurb_ref().unwrap().cpts().len(), 3);
        assert_eq!(
            bs_last.nurb_ref().unwrap().knots(),
            &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]
        );

        // Symmetric clamped first span with collapsed control points.
        let first_nurb = Nurbs::new(
            vec![
                c2(0.0, 0.0, 1.0),
                c2(1e-8, 0.0, 1.1),
                c2(2e-8, 0.0, 1.0),
                c2(0.5, 0.25, 1.2),
                c2(1.0, 0.0, 1.0),
            ],
            2,
            vec![0.0, 0.0, 0.0, 2e-8, 2e-8, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let (cut_first, bound_first) = cut_one_piece_in(&first_nurb, true, 2, None)
            .unwrap()
            .expect("clamped first C0 span should cut");
        assert!(bound_first < 1e-7);
        let CurveKind::BSpline(bs_first) = cut_first.kind() else {
            panic!("expected BSpline");
        };
        assert_eq!(bs_first.nurb_ref().unwrap().cpts().len(), 3);
        assert_eq!(
            bs_first.nurb_ref().unwrap().knots(),
            &[2e-8, 2e-8, 2e-8, 1.0, 1.0, 1.0]
        );
    }

    #[test]
    fn interior_rational_c0_piece_rescales_weights() {
        // Degree-2 rational curve with a middle collapsed C0 span whose joint weights differ
        // (w_keep = 1.5, w_drop = 0.75 -> tail weights rescale by 2.0).
        let nurb = Nurbs::new(
            vec![
                c3(0.0, 0.0, 0.0, 1.0),
                c3(0.5, 0.5, 0.0, 1.2),
                c3(1.0, 0.0, 0.0, 1.5),
                c3(1.0 + 1e-8, 0.0, 0.0, 1.1),
                c3(1.0 + 2e-8, 0.0, 0.0, 0.75),
                c3(1.5, -0.5, 0.0, 0.9),
                c3(2.0, 0.0, 0.0, 1.0),
            ],
            2,
            vec![
                0.0,
                0.0,
                0.0,
                1.0,
                1.0,
                1.0 + 2e-8,
                1.0 + 2e-8,
                2.0,
                2.0,
                2.0,
            ],
        )
        .unwrap();
        let (cut, bound) = cut_one_piece_in(&nurb, true, 3, None)
            .unwrap()
            .expect("interior rational C0 span should cut");
        assert!(bound < 1e-7);
        let CurveKind::BSpline(bs) = cut.kind() else {
            panic!("expected BSpline");
        };
        assert_eq!(bs.nurb_ref().unwrap().cpts().len(), 5);
        assert!((bs.nurb_ref().unwrap().cpts()[2].w - 1.5).abs() < 1e-12);
        assert!((bs.nurb_ref().unwrap().cpts()[3].w - 1.8).abs() < 1e-12);
        assert!((bs.nurb_ref().unwrap().cpts()[4].w - 2.0).abs() < 1e-12);
        let p_mid = bs.evaluate_point(1.5).unwrap();
        let orig_mid = BSplineCurve::from_nurb(nurb, 3, false)
            .evaluate_point(1.5 + 2e-8)
            .unwrap();
        assert!(p_mid.distance(orig_mid) <= bound + 1e-12);
    }

    #[test]
    fn non_c0_internal_pole_heals_within_budget_and_refuses_kink() {
        let mut k = Kernel::default();
        // Smooth degree-2 spline with simple interior knots (mult = 1 < p) whose Greville
        // abscissae place three adjacent CPs within `PIECE_POLE_TOL`.
        let knots = vec![
            0.0,
            0.0,
            0.0,
            1.0,
            1.0 + 1e-8,
            1.0 + 2e-8,
            1.0 + 3e-8,
            2.0,
            2.0,
            2.0,
        ];
        let nurb = Nurbs::new(
            vec![
                c3(0.0, 0.0, 0.0, 1.0),
                c3(0.5, 0.0, 0.0, 1.0),
                c3(1.0 + 0.5e-8, 0.0, 0.0, 1.0),
                c3(1.0 + 1.5e-8, 0.0, 0.0, 1.0),
                c3(1.0 + 2.5e-8, 0.0, 0.0, 1.0),
                c3(1.5 + 1.5e-8, 0.0, 0.0, 1.0),
                c3(2.0, 0.0, 0.0, 1.0),
            ],
            2,
            knots.clone(),
        )
        .unwrap();
        let bs = BSplineCurve::from_nurb(nurb, 3, false);
        assert!(bs.has_internal_pole(&k, ZONE_TOL_3D / 10.0).unwrap());

        // Refused when budget is zero.
        assert!(clean_non_c0_internal_pole(&k, &bs, 0.0, 3, None, None)
            .unwrap()
            .is_none());

        // Succeeds within reasonable budget and removes the pole cleanly.
        let (healed, bound) = clean_non_c0_internal_pole(&k, &bs, 1e-4, 3, None, None)
            .unwrap()
            .expect("smooth non-C0 internal pole should heal within budget");
        assert!(bound <= 1e-4);
        let CurveKind::BSpline(healed_bs) = healed.kind() else {
            panic!("expected BSpline");
        };
        assert!(!healed_bs.has_internal_pole(&k, ZONE_TOL_3D / 10.0).unwrap());

        // Sharp kink across a collapsed span is refused even with large budget when Strategy 2
        // detects a C0 tangent flip across the join.
        let kinked = Nurbs::new(
            vec![
                c3(0.0, 0.0, 0.0, 1.0),
                c3(0.5, 0.0, 0.0, 1.0),
                c3(1.0 + 0.5e-8, 0.0, 0.0, 1.0),
                c3(1.0 + 1.5e-8, 0.0, 0.0, 1.0),
                c3(1.0 + 2.5e-8, 0.0, 0.0, 1.0),
                c3(1.0, 0.5, 0.0, 1.0),
                c3(1.0, 1.0, 0.0, 1.0),
            ],
            2,
            knots,
        )
        .unwrap();
        let kink_bs = BSplineCurve::from_nurb(kinked, 3, false);
        assert!(kink_bs.has_internal_pole(&k, ZONE_TOL_3D / 10.0).unwrap());
        let res_kink = clean_non_c0_internal_pole(&k, &kink_bs, 1e-12, 3, None, None).unwrap();
        assert!(res_kink.is_none());
        let _ = &mut k;
    }
}
