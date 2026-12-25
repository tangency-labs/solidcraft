//! Not upstream (solidcore#3774): a crossing curve that ends where the intersection's crossing
//! curves meet (a node: the two surfaces touch there, and their normals are parallel) ends on
//! one span from the last trace station clear of the node, instead of the marcher's crawl into
//! it.
//!
//! The marcher's step shrinks as the normals turn parallel, so a trace that runs into a node
//! takes its last steps down to `1e-7` to `1e-9` in parameter (a cylinder tangent to a sphere at
//! its pole: the last 5e-6 mm in ten steps of 5e-7). Written one Hermite piece per step, those
//! spans have control legs under the check's coincident-point tolerance (`SmBSplineCurve` test 15)
//! and tangents the near-parallel normals leave ill-conditioned (test 14). Where the node is on a
//! surface's parametric singularity (the sphere's pole, where `u` is any), the point inversion
//! gives the end a `u` other than the branch's, and the UV curve turns there (test 13).
//!
//! [`end_at_nodes`] replaces that run, at an end of a crossing curve that one other crossing
//! curve's end at least meets (within the trace's tolerance), with one cubic span: from the trace
//! station that ends the last span longer than [`CRAWL_SHARE`] of the curve's domain, with that
//! station's point and tangent, to the curve's own end point, the span a parabola (its end
//! tangent `2 (P1 - P0) / h - d0`, the branch's direction as the station sees it). Each UV
//! curve's span is made the same way, and where its surface's parameters are singular at the
//! end (moving the end's `u` or `v` to the station's leaves its point where it is), the end takes
//! the station's `u` (or `v`): the branch's, not the inversion's, and the span leaves that
//! the span leaves that parameter line along the other parameter alone (a pole's meridian: no
//! u-rate at the pole). At a node the new family is kept only where each of its spans' sampled
//! points lies within the trace's tolerance of both surfaces (the 3D curve) or of the 3D curve
//! (each UV image); at a lone pole end (no other crossing curve meets it), the new span is kept
//! only where an outward-rounded interval enclosure proves the 3D-to-surface gap is within
//! `tol_3d` over the entire span on both surfaces (never on sampled points). In every case the
//! check must pass all three curves; anywhere else, and wherever building or measuring the span
//! fails (for any cause but cancellation), the curve stays as traced. The ends stay where they
//! are: the edges' vertices do not move.
//!
//! An offset joins the pieces of a branch that runs through a node by their directions there.
//! Where patches of a surface join at the node, a traced end can bend tens of degrees onto its
//! branch's line in its last step; the new span arrives without that bend, so two pieces that
//! ran on into each other no longer do, or a third does (solidcraft#36869). Under
//! [`NodeEnds::Paired`] such an end stays as traced ([`keeps_pairs`]); under
//! [`NodeEnds::Straight`], the default, it is noted, so a caller whose operation is refused can
//! try the other.
//!
//! A trace can also miss a node on the side of both faces by its last step (solidcraft#38458). Two
//! pipes of one radius that start on one circle and then part touch where their crossing curve
//! runs into that circle: every point of the circle there is on both surfaces, so where along it
//! the curve ends is known only to rounding. Far from the origin the curve arrived 1.3e-3 mm
//! beside the end found for it and turned sideways onto it in one step, a kink the check refuses;
//! or it stopped 6e-5 mm before the circle, and the loop stayed open. No other crossing curve ends
//! there (the circle is a touching curve), so the above leaves both. [`settled_end`] runs one span,
//! from a station further back, to where the trace was heading on that side ([`side_ahead`]), under
//! the same measurement and check. Any other end is left as it is.
//!
//! Upstream: none.

use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::offset_box::offset_of_base;
use crate::blend::fillet_section::series::{v_add, v_scale, v_sub, V3};
use crate::blend::fillet_section::station::{Nurbs, Partials};
use crate::curve::curve::{Curve, CurveKind};
use crate::error::Result;
use crate::geom::assert_array::ObjectKey;
use crate::geom::extent2d::Extent2d;
use crate::geom::nurbs_enclosure::{
    nurbs_partials_over_box_about, nurbs_partials_over_box_centred,
};
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::{Kernel, NodeEnds};
use crate::math::EFF_ZERO;
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::curve_enclosure::{curve_derivs_over, NurbsCurve};
use crate::nurbs::knots::Side;
use crate::offset::construction::sheets::PoleSide;
use crate::query::curve_surface_gap::trim_same_parameter_gap_bound_within;
use crate::surface::surface::exact_pieces::exact_nurbs_surface;
use crate::surface::surface::p2::{SurfaceKind, TsectCurveType};
use crate::surface::surface::Surface;

/// The share of a traced curve's domain under which [`end_at_nodes`] reads a run of spans at an
/// end as the marcher's crawl into a node (as the trace refit's floor, `TRACE_SPAN_SHARE`).
const CRAWL_SHARE: f64 = 1e-3;

/// How many stations before the last long span's end [`settled_end`] tries to start from.
const STATIONS_BACK: usize = 6;

/// The sine of the angle between two surfaces' normals under which [`side_ahead`] reads a trace's
/// end as beside a point where they touch.
const TOUCHING: f64 = 1e-3;

/// The points along the new span at which [`end_at_nodes`] measures a node span.
const SAMPLES: usize = 16;

/// Piece budget for the interval-subdivision proof of a lone pole end span
/// ([`offset_span_gap_bound`]).
const MAX_PROVED_PIECES: usize = 512;

/// Maximum bisection depth along the branch approaching a collapsed pole in
/// [`offset_span_gap_bound`].
const MAX_PROVED_DEPTH: u32 = 52;

#[inline]
fn v_dot(a: V3<Ivl>, b: V3<Ivl>) -> Ivl {
    (a.x * b.x + a.y * b.y) + a.z * b.z
}

#[inline]
fn v_cross(a: V3<Ivl>, b: V3<Ivl>) -> V3<Ivl> {
    V3 {
        x: a.y * b.z - a.z * b.y,
        y: a.z * b.x - a.x * b.z,
        z: a.x * b.y - a.y * b.x,
    }
}

#[inline]
fn v_neg(a: V3<Ivl>) -> V3<Ivl> {
    V3 {
        x: Ivl::new(-a.x.hi, -a.x.lo),
        y: Ivl::new(-a.y.hi, -a.y.lo),
        z: Ivl::new(-a.z.hi, -a.z.lo),
    }
}

/// A single exact collapsed boundary side of a NURBS net (`p == w * point` in exact real
/// arithmetic for every boundary control point, so the boundary tangent is identically zero).
#[derive(Clone, Copy)]
struct CollapsedPole {
    side: PoleSide,
    point: [f64; 3],
}

/// Exact canonical IEEE-754 representation `(-1)^sign * odd * 2^exp` of a finite nonzero `f64`,
/// with `odd` odd and `< 2^53`.
fn decode_nonzero_f64(x: f64) -> (bool, u128, i32) {
    let bits = x.to_bits();
    let sign = (bits >> 63) != 0;
    let exp_bits = ((bits >> 52) & 0x7ff) as i32;
    let frac = bits & ((1_u64 << 52) - 1);
    let (mantissa, exp) = if exp_bits == 0 {
        (frac, -1074)
    } else {
        ((1_u64 << 52) | frac, exp_bits - 1023 - 52)
    };
    let tz = mantissa.trailing_zeros();
    (sign, u128::from(mantissa >> tz), exp + (tz as i32))
}

/// Whether `a / b == c / d` in exact real arithmetic for finite `a, c` and positive finite `b, d`,
/// without floating-point rounding, underflow, or overflow.
fn exact_ratio_equal(a: f64, b: f64, c: f64, d: f64) -> bool {
    if a == 0.0 && c == 0.0 {
        return true;
    }
    if a == 0.0 || c == 0.0 {
        return false;
    }
    let (sa, ma, ea) = decode_nonzero_f64(a);
    let (_, mb, eb) = decode_nonzero_f64(b);
    let (sc, mc, ec) = decode_nonzero_f64(c);
    let (_, md, ed) = decode_nonzero_f64(d);
    // Product of two odd integers < 2^53 is odd and < 2^106 < 2^128, so (sign, odd, exp) is unique.
    sa == sc && (ma * md) == (mc * mb) && (ea + ed) == (ec + eb)
}

/// Detects a single exact collapsed boundary side of `net` whose clamped boundary control
/// points satisfy `p_i / w_i == p_ref / w_ref` in exact real arithmetic (so the boundary
/// tangent vanishes identically and the FTC pole-division identity holds everywhere on the
/// domain). Non-exact short boundaries (such as the `#28777` surface whose actual normal `+Z`
/// opposes its derivative limit `-Z`, or rational boundaries whose residual would underflow
/// in `f64`) return `None`, so they can only be enclosed via their actual proved-nonzero
/// cross product `B_u x B_v`.
fn detect_net_pole(net: &Nurbs) -> Option<CollapsedPole> {
    if net.nu < 2 || net.nv < 2 || net.p < 1 || net.q < 1 {
        return None;
    }
    let clamped = |knots: &[f64], start: usize, end: usize| -> bool {
        let Some(slice) = knots.get(start..=end) else {
            return false;
        };
        let Some(&first) = slice.first() else {
            return false;
        };
        first.is_finite() && slice.iter().all(|&x| x == first)
    };
    let cp = |i: usize, j: usize| -> Option<(Vec3, f64)> {
        let base = 4 * (i * net.nv + j);
        let x = *net.pw.get(base)?;
        let y = *net.pw.get(base + 1)?;
        let z = *net.pw.get(base + 2)?;
        let w = *net.pw.get(base + 3)?;
        if !(w.is_finite() && w > 0.0 && x.is_finite() && y.is_finite() && z.is_finite()) {
            return None;
        }
        Some((Vec3::new(x, y, z), w))
    };
    let check_line = |coords: Vec<(Vec3, f64)>| -> Option<[f64; 3]> {
        let (p_ref, w_ref) = coords
            .iter()
            .copied()
            .find(|&(_, w)| w == 1.0)
            .or_else(|| coords.first().copied())?;
        let pole = p_ref * (1.0 / w_ref);
        if !(pole.x.is_finite() && pole.y.is_finite() && pole.z.is_finite()) {
            return None;
        }
        for &(p, w) in &coords {
            if !(exact_ratio_equal(p.x, w, p_ref.x, w_ref)
                && exact_ratio_equal(p.y, w, p_ref.y, w_ref)
                && exact_ratio_equal(p.z, w, p_ref.z, w_ref))
            {
                return None;
            }
        }
        Some([pole.x, pole.y, pole.z])
    };

    let candidates = [
        (
            PoleSide::V1,
            clamped(&net.v, net.nv, net.nv + net.q),
            (0..net.nu)
                .map(|i| cp(i, net.nv - 1))
                .collect::<Option<Vec<_>>>(),
        ),
        (
            PoleSide::V0,
            clamped(&net.v, 0, net.q),
            (0..net.nu).map(|i| cp(i, 0)).collect::<Option<Vec<_>>>(),
        ),
        (
            PoleSide::U1,
            clamped(&net.u, net.nu, net.nu + net.p),
            (0..net.nv)
                .map(|j| cp(net.nu - 1, j))
                .collect::<Option<Vec<_>>>(),
        ),
        (
            PoleSide::U0,
            clamped(&net.u, 0, net.p),
            (0..net.nv).map(|j| cp(0, j)).collect::<Option<Vec<_>>>(),
        ),
    ];
    let mut found: Option<CollapsedPole> = None;
    for (side, is_clamped, pts) in candidates {
        if !is_clamped {
            continue;
        }
        if let Some(point) = pts.and_then(check_line) {
            if found.is_some() {
                return None;
            }
            found = Some(CollapsedPole { side, point });
        }
    }
    found
}

/// Extends `[ua, ub, va, vb]` to touch the collapsed pole boundary `side` of `dom`.
fn extend_box_to_pole(side: PoleSide, dom: &Extent2d, [ua, ub, va, vb]: [f64; 4]) -> [f64; 4] {
    match side {
        PoleSide::V1 => [ua, ub, va, dom.v_max()],
        PoleSide::V0 => [ua, ub, dom.v_min(), vb],
        PoleSide::U1 => [ua, dom.u_max(), va, vb],
        PoleSide::U0 => [dom.u_min(), ub, va, vb],
    }
}

/// Partials of `net` over `[ua, ub, va, vb]`, shifted about `pole` when known (preventing
/// rational cancellation near a pole far from the origin) or centred on each piece otherwise.
fn partials_over_box_shifted(
    net: &Nurbs,
    [ua, ub, va, vb]: [f64; 4],
    lk: usize,
    continuity: usize,
    about: Option<[f64; 3]>,
) -> Result<Option<(Partials<Ivl>, [f64; 3])>> {
    if let Some(a) = about {
        let Some(p) = soft(nurbs_partials_over_box_about(
            net, ua, ub, va, vb, lk, continuity, a,
        ))?
        else {
            return Ok(None);
        };
        Ok(Some((p, a)))
    } else {
        let Some(p) = soft(nurbs_partials_over_box_centred(
            net, ua, ub, va, vb, lk, continuity,
        ))?
        else {
            return Ok(None);
        };
        Ok(Some((p, [0.0; 3])))
    }
}

#[inline]
fn add_shift(v: V3<Ivl>, shift: [f64; 3]) -> V3<Ivl> {
    if shift == [0.0; 3] {
        v
    } else {
        v_add(
            v,
            V3 {
                x: Ivl::from(shift[0]),
                y: Ivl::from(shift[1]),
                z: Ivl::from(shift[2]),
            },
        )
    }
}

#[inline]
fn v_width(a: V3<Ivl>) -> f64 {
    (a.x.hi - a.x.lo) + (a.y.hi - a.y.lo) + (a.z.hi - a.z.lo)
}

/// Outward-rounded enclosure of an offset surface `Q(u, v) = B(u, v) + d * n(u, v)` over
/// `[ua, ub] x [va, vb]` inside `dom`, handling both regular regions (`|B_u x B_v| >= EFF_ZERO`)
/// and an exact collapsed pole boundary `pole`. For an exact collapsed pole, the FTC identity
/// factors out the vanishing distance to the pole identically on every box so the normal
/// enclosure stays tight all the way to the pole; where the direct cross product is also
/// proved nonzero (`|B_u x B_v| >= EFF_ZERO`, e.g. at a single interior midpoint), the
/// narrower of the two proved enclosures is kept. Non-exact boundaries never fall back to a
/// derivative limit and require `|B_u x B_v| >= EFF_ZERO`. Returns `Ok(None)` when the box
/// cannot be enclosed (never guesses).
fn enclose_offset_box(
    net: &Nurbs,
    d: f64,
    pole: Option<CollapsedPole>,
    dom: &Extent2d,
    uv_box: [f64; 4],
) -> Result<Option<V3<Ivl>>> {
    let about = pole.map(|p| p.point);
    if d == 0.0 {
        let Some((b0, shift)) = partials_over_box_shifted(net, uv_box, 0, 0, about)? else {
            return Ok(None);
        };
        return Ok(Some(add_shift(b0.at(0, 0), shift)));
    }
    let Some((b1, shift)) = partials_over_box_shifted(net, uv_box, 1, 0, about)? else {
        return Ok(None);
    };
    let pos = add_shift(b1.at(0, 0), shift);
    let bu = b1.at(1, 0);
    let bv = b1.at(0, 1);
    let c = v_cross(bu, bv);
    let m_len = v_dot(c, c).sqrt();
    let n_direct =
        (m_len.lo > 0.0 && m_len.hi.is_finite()).then(|| v_scale(c, Ivl::from(1.0) / m_len));

    let mut n_ftc: Option<V3<Ivl>> = None;
    if let Some(CollapsedPole { side, .. }) = pole {
        let ext = extend_box_to_pole(side, dom, uv_box);
        if let Some((b2_ext, _)) = partials_over_box_shifted(net, ext, 2, 1, about)? {
            let d_int = b2_ext.at(1, 1);
            let raw = match side {
                PoleSide::V1 => v_cross(v_neg(d_int), bv),
                PoleSide::V0 => v_cross(d_int, bv),
                PoleSide::U1 => v_cross(bu, v_neg(d_int)),
                PoleSide::U0 => v_cross(bu, d_int),
            };
            let len = v_dot(raw, raw).sqrt();
            if len.lo > 0.0 && len.hi.is_finite() {
                n_ftc = Some(v_scale(raw, Ivl::from(1.0) / len));
            }
        }
    }

    if m_len.lo >= EFF_ZERO {
        if let Some(nd) = n_direct {
            let best = match n_ftc {
                Some(nf) if v_width(nf) < v_width(nd) => nf,
                _ => nd,
            };
            return Ok(Some(v_add(pos, v_scale(best, Ivl::from(d)))));
        }
    }
    if let Some(nf) = n_ftc {
        return Ok(Some(v_add(pos, v_scale(nf, Ivl::from(d)))));
    }
    Ok(None)
}

/// Outward-rounded enclosure of the first partials `(Q_u, Q_v)` of `Q(u, v) = B(u, v) + d n`
/// over `uv_box` where `Q` is proved `C^1`. For an exact collapsed pole, differentiates the
/// FTC-divided normal `N = (-D) x B_v` (with `D = int_0^1 B_uv dtheta`, `D_v in 0.5 * B_uvv`,
/// `D_u in B_uuv`, and symmetrically for V0/U1/U0), keeping `Q_u` and `Q_v` strictly `O(1)`
/// right up to the pole with zero `1/(v_1 - v)` blowup.
fn enclose_offset_first_partials(
    net: &Nurbs,
    d: f64,
    pole: Option<CollapsedPole>,
    dom: &Extent2d,
    uv_box: [f64; 4],
) -> Result<Option<(V3<Ivl>, V3<Ivl>)>> {
    let about = pole.map(|p| p.point);
    if d == 0.0 {
        let Some((b1, _)) = partials_over_box_shifted(net, uv_box, 1, 1, about)? else {
            return Ok(None);
        };
        return Ok(Some((b1.at(1, 0), b1.at(0, 1))));
    }
    let Some((b2, _)) = partials_over_box_shifted(net, uv_box, 2, 2, about)? else {
        return Ok(None);
    };
    if let Some(CollapsedPole { side, .. }) = pole {
        let ext = extend_box_to_pole(side, dom, uv_box);
        if let Some((b3_ext, _)) = partials_over_box_shifted(net, ext, 3, 2, about)? {
            let half = Ivl::from(0.5);
            let d0 = b3_ext.at(1, 1);
            let (bu, bv) = (b2.at(1, 0), b2.at(0, 1));
            let (b20, b11, b02) = (b2.at(2, 0), b2.at(1, 1), b2.at(0, 2));
            let (n_raw, nu_raw, nv_raw) = match side {
                PoleSide::V1 => {
                    let du = b3_ext.at(2, 1);
                    let dv = v_scale(b3_ext.at(1, 2), half);
                    let neg_d = v_neg(d0);
                    (
                        v_cross(neg_d, bv),
                        v_add(v_cross(v_neg(du), bv), v_cross(neg_d, b11)),
                        v_add(v_cross(v_neg(dv), bv), v_cross(neg_d, b02)),
                    )
                }
                PoleSide::V0 => {
                    let du = b3_ext.at(2, 1);
                    let dv = v_scale(b3_ext.at(1, 2), half);
                    (
                        v_cross(d0, bv),
                        v_add(v_cross(du, bv), v_cross(d0, b11)),
                        v_add(v_cross(dv, bv), v_cross(d0, b02)),
                    )
                }
                PoleSide::U1 => {
                    let du = v_scale(b3_ext.at(2, 1), half);
                    let dv = b3_ext.at(1, 2);
                    let neg_d = v_neg(d0);
                    (
                        v_cross(bu, neg_d),
                        v_add(v_cross(b20, neg_d), v_cross(bu, v_neg(du))),
                        v_add(v_cross(b11, neg_d), v_cross(bu, v_neg(dv))),
                    )
                }
                PoleSide::U0 => {
                    let du = v_scale(b3_ext.at(2, 1), half);
                    let dv = b3_ext.at(1, 2);
                    (
                        v_cross(bu, d0),
                        v_add(v_cross(b20, d0), v_cross(bu, du)),
                        v_add(v_cross(b11, d0), v_cross(bu, dv)),
                    )
                }
            };
            let m_len = v_dot(n_raw, n_raw).sqrt();
            if m_len.lo > 0.0 && m_len.hi.is_finite() {
                let inv_len = Ivl::from(1.0) / m_len;
                let n = v_scale(n_raw, inv_len);
                let mu = v_dot(n, nu_raw);
                let mv = v_dot(n, nv_raw);
                let nu = v_scale(v_sub(nu_raw, v_scale(n, mu)), inv_len);
                let nv = v_scale(v_sub(nv_raw, v_scale(n, mv)), inv_len);
                let d_ivl = Ivl::from(d);
                return Ok(Some((
                    v_add(bu, v_scale(nu, d_ivl)),
                    v_add(bv, v_scale(nv, d_ivl)),
                )));
            }
        }
    }
    let c = v_cross(b2.at(1, 0), b2.at(0, 1));
    let m_len = v_dot(c, c).sqrt();
    if !(m_len.lo >= EFF_ZERO && m_len.hi.is_finite()) {
        return Ok(None);
    }
    let q1 = offset_of_base(&b2, Ivl::from(d), 1);
    Ok(Some((q1.at(1, 0), q1.at(0, 1))))
}

/// Outward-rounded interval proof of `sup_{t in [lo, hi]} |c3(t) - srf(uv(t))| <= tol_3d` for
/// an [`OffsetSurface`] whose base (and optional extension) has an exact NURBS net, including
/// spans reaching a collapsed pole where [`trim_same_parameter_gap_bound_within`] cannot divide
/// by `|B_u x B_v|` or declines an extensible offset. Returns `Ok(Some(bound))` only when
/// every subinterval of `[lo, hi]` is proved within `tol_3d`.
fn offset_span_gap_bound(
    k: &Kernel,
    srf: &Surface,
    c3: &Curve,
    uv: &Curve,
    [lo, hi]: [f64; 2],
    tol_3d: f64,
    uv_span_hull: [f64; 4],
) -> Result<Option<f64>> {
    let SurfaceKind::OffsetSurface(off) = srf.kind() else {
        return Ok(None);
    };
    let base = off.base_surface();
    if matches!(base.kind(), SurfaceKind::OffsetSurface(_)) {
        return Ok(None);
    }
    let d = off.offset_distance();
    if !d.is_finite() {
        return Ok(None);
    }
    let Some(base_bs) = exact_nurbs_surface(k, base)? else {
        return Ok(None);
    };
    let Some(base_net) = soft(Nurbs::of(&base_bs))? else {
        return Ok(None);
    };
    let base_dom = base.natural_uv_domain_with_nurb(k)?;
    let base_pole = detect_net_pole(&base_net);

    let ext_data = off.with_extended_base_surface(|ext| -> Result<Option<(Nurbs, Extent2d)>> {
        let Some(es) = ext else {
            return Ok(None);
        };
        let Some(ebs) = exact_nurbs_surface(k, es)? else {
            return Ok(None);
        };
        let Some(enet) = soft(Nurbs::of(&ebs))? else {
            return Ok(None);
        };
        let edom = es.natural_uv_domain_with_nurb(k)?;
        Ok(Some((enet, edom)))
    })?;

    let (CurveKind::BSpline(c3_bs), CurveKind::BSpline(uv_bs)) = (c3.kind(), uv.kind()) else {
        return Ok(None);
    };
    let (Some(c3_nc), Some(uv_nc)) = (soft(NurbsCurve::of(c3_bs))?, soft(NurbsCurve::of(uv_bs))?)
    else {
        return Ok(None);
    };

    let [hull_u0, hull_u1, hull_v0, hull_v1] = uv_span_hull;
    let clamp_uv = |w_box: V3<Ivl>| -> Option<[f64; 4]> {
        // Intersect the outward-rounded curve enclosure with the exact non-rational Bezier
        // control-polygon convex hull of this span so endpoint rounding does not push a
        // boundary coordinate 1 ULP past the surface's knot domain.
        let ua = w_box.x.lo.max(hull_u0);
        let ub = w_box.x.hi.min(hull_u1);
        let va = w_box.y.lo.max(hull_v0);
        let vb = w_box.y.hi.min(hull_v1);
        (ua.is_finite()
            && ub.is_finite()
            && va.is_finite()
            && vb.is_finite()
            && ua <= ub
            && va <= vb)
            .then_some([ua, ub, va, vb])
    };
    let select_net =
        |[ua, ub, va, vb]: [f64; 4]| -> Option<(&Nurbs, &Extent2d, Option<CollapsedPole>)> {
            let in_base = ua >= base_dom.u_min()
                && ub <= base_dom.u_max()
                && va >= base_dom.v_min()
                && vb <= base_dom.v_max();
            if in_base {
                return Some((&base_net, &base_dom, base_pole));
            }
            if let Some((ref enet, ref edom)) = ext_data {
                let outside_base = ub < base_dom.u_min()
                    || ua > base_dom.u_max()
                    || vb < base_dom.v_min()
                    || va > base_dom.v_max();
                let in_ext = ua >= edom.u_min()
                    && ub <= edom.u_max()
                    && va >= edom.v_min()
                    && vb <= edom.v_max();
                if outside_base && in_ext {
                    return Some((enet, edom, None));
                }
            }
            None
        };

    let mut stack = vec![(lo, hi, 0_u32)];
    let mut pieces = 1_usize;
    let mut proved_max = 0.0_f64;

    while let Some((ta, tb, depth)) = stack.pop() {
        k.check_cancelled("intersect::node_ends")?;
        let Some(c_d) = soft(curve_derivs_over(&c3_nc, Ivl::new(ta, tb), 1, None))? else {
            return Ok(None);
        };
        let Some(w_d) = soft(curve_derivs_over(&uv_nc, Ivl::new(ta, tb), 1, None))? else {
            return Ok(None);
        };
        let (Some(&c_box), Some(&c_vel), Some(&w_box), Some(&w_vel)) =
            (c_d.first(), c_d.get(1), w_d.first(), w_d.get(1))
        else {
            return Ok(None);
        };
        let Some(uv_box) = clamp_uv(w_box) else {
            return Ok(None);
        };
        let tm = 0.5 * (ta + tb);

        if let Some((net, dom, pole)) = select_net(uv_box) {
            // 1. Zero-order box check: closes small pieces (including at a collapsed pole).
            if let Some(q_box) = enclose_offset_box(net, d, pole, dom, uv_box)? {
                let diff = v_sub(c_box, q_box);
                let dist = v_dot(diff, diff).sqrt();
                if dist.lo > tol_3d {
                    return Ok(None);
                }
                if dist.hi.is_finite() && dist.hi <= tol_3d {
                    proved_max = proved_max.max(dist.hi);
                    continue;
                }
            }
            // 2. First-order mean-value form g(t) in g(tm) + (t - tm) * g'([ta, tb]):
            //    converges quadratically on every smooth piece away from the pole and
            //    proves early rejection whenever |g(tm)|.lo > tol_3d.
            if let (Some(cm_d), Some(wm_d)) = (
                soft(curve_derivs_over(&c3_nc, Ivl::from(tm), 0, None))?,
                soft(curve_derivs_over(&uv_nc, Ivl::from(tm), 0, None))?,
            ) {
                if let (Some(&c_mid), Some(&w_mid)) = (cm_d.first(), wm_d.first()) {
                    if let Some(m_uv) = clamp_uv(w_mid) {
                        if let Some(q_mid) = enclose_offset_box(net, d, pole, dom, m_uv)? {
                            let g_mid = v_sub(c_mid, q_mid);
                            let mid_dist = v_dot(g_mid, g_mid).sqrt();
                            if mid_dist.lo > tol_3d {
                                return Ok(None);
                            }
                            if let Some((qu, qv)) =
                                enclose_offset_first_partials(net, d, pole, dom, uv_box)?
                            {
                                let q_vel = v_add(v_scale(qu, w_vel.x), v_scale(qv, w_vel.y));
                                let g_vel = v_sub(c_vel, q_vel);
                                let dt = Ivl::new(ta, tb) - Ivl::from(tm);
                                let diff_mv = v_add(g_mid, v_scale(g_vel, dt));
                                let dist_mv = v_dot(diff_mv, diff_mv).sqrt();
                                if dist_mv.hi.is_finite() && dist_mv.hi <= tol_3d {
                                    proved_max = proved_max.max(dist_mv.hi);
                                    continue;
                                }
                            }
                        }
                    }
                }
            }
        }

        if depth >= MAX_PROVED_DEPTH || pieces >= MAX_PROVED_PIECES || !(ta < tm && tm < tb) {
            return Ok(None);
        }
        pieces += 1;
        stack.push((tm, tb, depth + 1));
        stack.push((ta, tm, depth + 1));
    }

    Ok(Some(proved_max))
}

/// Proved upper bound on `sup_{t in [lo, hi]} |c3(t) - srf(uv(t))|` within `tol_3d` for a
/// lone pole replacement span (`at_pole && !at_node`): tries the kernel's certified
/// [`trim_same_parameter_gap_bound_within`] first, and falls back to [`offset_span_gap_bound`]
/// for offset surfaces (including extensible offsets and collapsed poles). Never falls back
/// to sampled points.
fn proved_span_gap_bound(
    k: &Kernel,
    srf: &Surface,
    c3: &Curve,
    uv: &Curve,
    [lo, hi]: [f64; 2],
    tol_3d: f64,
    uv_span_hull: [f64; 4],
) -> Result<Option<f64>> {
    if let Some(bound) = soft(trim_same_parameter_gap_bound_within(
        k,
        srf,
        c3,
        uv,
        [lo, hi],
        tol_3d * 0.01,
        [tol_3d, tol_3d],
        Some(256),
    ))?
    .flatten()
    {
        if bound.is_finite() && bound <= tol_3d {
            return Ok(Some(bound));
        }
    }
    offset_span_gap_bound(k, srf, c3, uv, [lo, hi], tol_3d, uv_span_hull)
}

/// Exact `[u_min, u_max, v_min, v_max]` convex hull of the new cubic Bezier span's 4 control
/// points in `q` (at index `0..4` for `start`, or the last 4 points for `!start`).
fn new_span_uv_hull(q: &Pieces, start: bool) -> Option<[f64; 4]> {
    let slice = if start {
        q.points.get(..4)?
    } else {
        let len = q.points.len();
        q.points.get(len.checked_sub(4)?..)?
    };
    let first = *slice.first()?;
    let mut u0 = first.x;
    let mut u1 = first.x;
    let mut v0 = first.y;
    let mut v1 = first.y;
    for p in slice.iter().skip(1) {
        u0 = u0.min(p.x);
        u1 = u1.max(p.x);
        v0 = v0.min(p.y);
        v1 = v1.max(p.y);
    }
    Some([u0, u1, v0, v1])
}

/// The sine of the angle within which two ends at a node run straight on into each other
/// ([`runs_on`]): half a degree, the angle an offset's join of two pieces through a tangent
/// point allows them.
const RUNS_ON: f64 = 8.7e-3;

/// `r` with every error but a cancellation as `None`: this step is a cleanup of curves the
/// trace has already made, so whatever stops it (an unported evaluation, a preparation a
/// read-only solve asks for, any status) leaves those curves as they are, and only a stop the
/// caller asked for goes on up.
///
/// # Errors
///
/// A cancellation ([`crate::error::SolidError::is_cancelled`]).
fn soft<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// A check's answer, where it could not run (for any cause but cancellation) `false`: not
/// verified.
///
/// # Errors
///
/// A cancellation.
fn verified(r: Result<bool>) -> Result<bool> {
    Ok(soft(r)?.unwrap_or(false))
}

/// A piecewise cubic Bézier curve as the trace writes it (degree 3, every inner knot held three
/// times, the ends four): its unique knots and its control points (`3 n + 1` for `n` spans).
struct Pieces {
    knots: Vec<f64>,
    points: Vec<Point3>,
}

impl Pieces {
    /// The curve's end point, its first where `start`.
    fn end(&self, start: bool) -> Option<Point3> {
        if start {
            self.points.first().copied()
        } else {
            self.points.last().copied()
        }
    }

    /// The curve's end parameter, its first where `start`.
    fn end_knot(&self, start: bool) -> Option<f64> {
        if start {
            self.knots.first().copied()
        } else {
            self.knots.last().copied()
        }
    }
}

/// `c` as [`Pieces`], `None` where it is not one (another degree, a rational curve, other
/// multiplicities: a curve the trace did not write as it is).
fn pieces(c: &Curve) -> Result<Option<Pieces>> {
    let CurveKind::BSpline(b) = c.kind() else {
        return Ok(None);
    };
    if b.degree()? != 3 || b.is_rational()? {
        return Ok(None);
    }
    let (knots, mults) = b.knots(None)?;
    let n = knots.len();
    if n < 2 {
        return Ok(None);
    }
    let held = mults
        .iter()
        .enumerate()
        .all(|(i, &m)| m == if i == 0 || i + 1 == n { 4 } else { 3 });
    let cps = b.control_points()?;
    if !held || cps.len() != 3 * (n - 1) + 1 {
        return Ok(None);
    }
    let points = cps
        .iter()
        .map(|p| {
            Point3::new(
                p.x,
                p.y,
                if p.z.is_finite() && p.z.abs() < 1e300 {
                    p.z
                } else {
                    0.0
                },
            )
        })
        .collect();
    Ok(Some(Pieces { knots, points }))
}

/// The curve of `dim` with `knots` (unique) and the Bézier `points`, as the trace writes one.
fn curve_of(dim: u64, knots: &[f64], points: &[Point3]) -> Result<Curve> {
    let n = knots.len();
    let mults: Vec<usize> = (0..n)
        .map(|i| if i == 0 || i + 1 == n { 4 } else { 3 })
        .collect();
    Ok(Curve::from(BSplineCurve::create_canonical(
        &CanonicalData {
            dim,
            degree: 3,
            control_points: points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &mults,
            knots,
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        },
    )?))
}

/// The point and first derivative of `c` at `t`, taken from the side of `t` away from the end
/// that `start` names (the span kept).
fn point_and_tangent(k: &Kernel, c: &Curve, t: f64, start: bool) -> Result<(Point3, Vec3)> {
    let d = c.evaluate(k, t, 1, !start, false)?;
    match d.as_slice() {
        [p, v, ..] => Ok((*p, *v)),
        _ => Err(crate::error::SolidError::invalid_input(
            "intersect::node_ends",
            "an evaluation without its derivative",
        )),
    }
}

/// `p` with its run at the end `start` names (from knot index `m` on, for the end, or up to it,
/// for the start) replaced by one span from the station at that knot, with tangent `d0` (per unit
/// parameter), to the curve's end point `end`; `flat` names a component of the end's derivative
/// that is zero (a UV curve ending on its surface's singular parameter line). The span ends at
/// parameter `t_end` with the derivative `arriving`, a parabola's where that is `None`.
#[allow(clippy::too_many_arguments)] // the span's two ends
fn with_end_span(
    p: &Pieces,
    m: usize,
    start: bool,
    d0: Vec3,
    end: Point3,
    flat: Option<usize>,
    t_end: f64,
    arriving: Option<Vec3>,
) -> Option<Pieces> {
    // the end's derivative with the component `flat` names zeroed: a UV curve leaving a
    // surface's singular parameter line runs off it along the other parameter alone (a pole's
    // meridian: no u-rate)
    let flatten = |mut d: Vec3| {
        match flat {
            Some(0) => d.x = 0.0,
            Some(1) => d.y = 0.0,
            _ => {}
        }
        d
    };
    if start {
        // the run is spans 0 .. m: kept from knot m on
        let t0 = *p.knots.get(m)?;
        let h = t0 - t_end;
        let p0 = *p.points.get(3 * m)?;
        // the span runs from `end` (at t_end) to `p0` (at t0), arriving with d0
        let d_end = flatten(arriving.unwrap_or_else(|| (p0 - end) * (2.0 / h) - d0));
        let mut knots = vec![t_end];
        knots.extend_from_slice(p.knots.get(m..)?);
        let mut points = vec![end, end + d_end * (h / 3.0), p0 - d0 * (h / 3.0)];
        points.extend_from_slice(p.points.get(3 * m..)?);
        Some(Pieces { knots, points })
    } else {
        let t0 = *p.knots.get(m)?;
        let h = t_end - t0;
        let p0 = *p.points.get(3 * m)?;
        let d_end = flatten(arriving.unwrap_or_else(|| (end - p0) * (2.0 / h) - d0));
        let mut knots = p.knots.get(..=m)?.to_vec();
        knots.push(t_end);
        let mut points = p.points.get(..=3 * m)?.to_vec();
        points.extend_from_slice(&[p0 + d0 * (h / 3.0), end - d_end * (h / 3.0), end]);
        Some(Pieces { knots, points })
    }
}

/// The knot index the run of short spans at the end `start` names begins at (the knot the last
/// long span ends on), `None` where the end has no such run of at least `least` spans or the
/// curve is all short spans.
fn crawl_start(knots: &[f64], start: bool, least: usize) -> Option<usize> {
    let n = knots.len();
    let (first, last) = (*knots.first()?, *knots.last()?);
    let floor = CRAWL_SHARE * (last - first);
    if !(floor.is_finite() && floor > 0.0) || n < 3 {
        return None;
    }
    let short = |i: usize| {
        knots
            .get(i + 1)
            .zip(knots.get(i))
            .is_some_and(|(b, a)| b - a < floor)
    };
    if start {
        let mut m = 0;
        while m + 1 < n && short(m) {
            m += 1;
        }
        // enough short spans, and a long one kept after them
        (m >= least && m + 1 < n).then_some(m)
    } else {
        let mut m = n - 1;
        while m >= 1 && short(m - 1) {
            m -= 1;
        }
        (n - 1 - m >= least && m >= 1).then_some(m)
    }
}

/// `uv_end`, the end of a UV curve on `srf`, moved onto the branch where `srf`'s parameters are
/// singular there, with the parameter that is singular (0 for `u`, 1 for `v`): where a change of
/// `u` (or `v`) at the end leaves its point within `same` of where it is (the sphere's pole: any
/// `u`), the end takes the station's `u` (or `v`), its branch's. The end as it is, and `None`,
/// otherwise.
fn branch_end(
    k: &Kernel,
    srf: &Surface,
    uv_end: Point3,
    uv_station: Point3,
    same: f64,
) -> Result<(Point3, Option<usize>)> {
    let Some(at) = soft(srf.evaluate_point(k, Point2::new(uv_end.x, uv_end.y)))? else {
        return Ok((uv_end, None));
    };
    // a change of the parameter `axis` at the end: to the station's, or a step where that is the
    // end's own
    let probe = |end: f64, station: f64| {
        if station == end {
            end + 1e-3 * (1.0 + end.abs())
        } else {
            station
        }
    };
    for axis in [0, 1] {
        let moved = if axis == 0 {
            Point2::new(probe(uv_end.x, uv_station.x), uv_end.y)
        } else {
            Point2::new(uv_end.x, probe(uv_end.y, uv_station.y))
        };
        if let Some(p) = soft(srf.evaluate_point(k, moved))? {
            if p.distance(at) <= same {
                let to = if axis == 0 {
                    Point3::new(uv_station.x, uv_end.y, 0.0)
                } else {
                    Point3::new(uv_end.x, uv_station.y, 0.0)
                };
                return Ok((to, Some(axis)));
            }
        }
    }
    Ok((uv_end, None))
}

/// One end of a crossing curve as traced: the curve, which end (`start`: its first), its point
/// and its unit direction out of the curve (`None` where its derivative is zero there or does not
/// evaluate).
struct End {
    curve: usize,
    start: bool,
    point: Point3,
    outward: Option<Vec3>,
}

impl End {
    /// The end of `c`, the curve `curve`, that `start` names.
    fn of(k: &Kernel, c: &Curve, curve: usize, start: bool) -> Result<Self> {
        let ivl = c.natural_interval();
        let t = if start { ivl.min() } else { ivl.max() };
        let point = c.evaluate_point(k, t)?;
        let outward = soft(point_and_tangent(k, c, t, start))?
            .and_then(|(_, d)| if start { -d } else { d }.length_and_unit())
            .map(|(_, unit)| unit);
        Ok(Self {
            curve,
            start,
            point,
            outward,
        })
    }

    /// Whether `other` is this same end of this same curve.
    fn is(&self, other: &Self) -> bool {
        (self.curve, self.start) == (other.curve, other.start)
    }
}

/// Whether the ends `a` and `b` run straight on into each other: two ends within `tol_3d`, their
/// directions out of their curves opposite within an angle of sine `sine`.
fn runs_on(a: &End, b: &End, tol_3d: f64, sine: f64) -> bool {
    !a.is(b)
        && a.point.distance(b.point) <= tol_3d
        && a.outward
            .zip(b.outward)
            .is_some_and(|(a, b)| a.dot(b) < 0.0 && a.cross(b).length() <= sine)
}

/// The ends of `ends` that run on into `end` within [`RUNS_ON`].
fn partners<'a>(end: &'a End, ends: &'a [End], tol_3d: f64) -> impl Iterator<Item = &'a End> {
    ends.iter()
        .filter(move |o| runs_on(end, o, tol_3d, RUNS_ON))
}

/// Whether the ends of `ends` (as traced) that run on into each other still do, and no other end
/// into them, with the end `new` in place of its traced one: an end that another runs on from
/// turns by at most half of what the angle between them leaves of [`RUNS_ON`], so they still do
/// when both turn, and one that none does is not turned onto the line of two that do. One turned
/// to meet an end that had none is what the new span is for.
fn keeps_pairs(new: &End, ends: &[End], tol_3d: f64) -> bool {
    let Some(traced) = ends.iter().find(|e| e.is(new)) else {
        return true;
    };
    if partners(traced, ends, tol_3d).next().is_none() {
        // (an end of the pair may itself turn, by half of the angle at most)
        return !ends.iter().any(|e| {
            runs_on(new, e, tol_3d, 1.5 * RUNS_ON) && partners(e, ends, tol_3d).next().is_some()
        });
    }
    let (Some(was), Some(is)) = (traced.outward, new.outward) else {
        return false;
    };
    let turned = was.cross(is).length();
    was.dot(is) > 0.0
        && partners(traced, ends, tol_3d)
            .filter_map(|o| o.outward)
            .all(|o| was.cross(o).length() + 2.0 * turned <= RUNS_ON)
}

/// Whether the check passes `c` (on `surface` for a UV curve); a check that cannot run for any
/// cause but cancellation does not verify it ([`verified`]), so it does not pass.
pub(super) fn passes(k: &Kernel, c: &Curve, surface: Option<&Surface>) -> Result<bool> {
    let CurveKind::BSpline(b) = c.kind() else {
        return Ok(true);
    };
    verified(b.assert_valid_on(k, None, true, ObjectKey(0), surface))
}

/// What [`end_at_nodes`] makes of one end of crossing curve `ii`: its three curves with the new
/// end span and the deviation measured on it, `None` where the end is left as traced.
#[allow(clippy::too_many_arguments)] // the intersector's curve arrays
fn new_end(
    k: &Kernel,
    srf1: &Surface,
    srf2: &Surface,
    tol_3d: f64,
    (c3, u1, u2): (&Curve, &Curve, &Curve),
    ends: &[End],
    ii: usize,
    start: bool,
) -> Result<Option<(Curve, Curve, Curve, f64)>> {
    let (Some(p3), Some(q1), Some(q2)) = (pieces(c3)?, pieces(u1)?, pieces(u2)?) else {
        return Ok(None);
    };
    if p3.knots != q1.knots || p3.knots != q2.knots {
        return Ok(None);
    }
    let Some(m) = crawl_start(&p3.knots, start, 2) else {
        return Ok(None);
    };
    let (Some(end3), Some(e1), Some(e2), Some(t)) = (
        p3.end(start),
        q1.end(start),
        q2.end(start),
        p3.end_knot(start),
    ) else {
        return Ok(None);
    };
    let to = Target {
        t,
        ends: [end3, e1, e2],
        arriving: None,
    };
    let pieces = [&p3, &q1, &q2];
    let curves = (c3, u1, u2);
    span_from(
        k, srf1, srf2, tol_3d, curves, pieces, ends, ii, start, m, &to, true,
    )
}

/// Where a new end span runs to: its end parameter, the end points of the 3D and the two UV curves
/// there, and the derivatives they arrive with (`None`: a parabola's).
struct Target {
    t: f64,
    ends: [Point3; 3],
    arriving: Option<[Vec3; 3]>,
}

/// Whether the UV point `p` lies inside `dom`, off every side by more than its rounding.
fn off_the_sides(p: Point3, dom: &Extent2d) -> bool {
    let off = 2.0 * EFF_ZERO * (1.0 + dom.max_dimension());
    let (lo, hi) = (dom.min(), dom.max());
    p.x > lo.x + off && p.x < hi.x - off && p.y > lo.y + off && p.y < hi.y - off
}

/// The point at which the line from `p` along `d` first meets a side of `dom`, and the step to it
/// in units of `d`.
fn first_side(p: Point3, d: Vec3, dom: &Extent2d) -> Option<(Point3, f64)> {
    let (lo, hi) = (dom.min(), dom.max());
    let mut first: Option<(Point3, f64)> = None;
    for (axis, at, rate, low, high) in [(0, p.x, d.x, lo.x, hi.x), (1, p.y, d.y, lo.y, hi.y)] {
        let side = if rate > 0.0 { high } else { low };
        let step = (side - at) / rate;
        if !(step.is_finite() && step > 0.0) || first.is_some_and(|(_, s)| s <= step) {
            continue;
        }
        let q = p + d * step;
        let q = if axis == 0 {
            Point3::new(side, q.y, 0.0)
        } else {
            Point3::new(q.x, side, 0.0)
        };
        first = Some((q, step));
    }
    first
}

/// Where a trace that ran up to a side of both domains, beside a point where the surfaces touch
/// there, meets it: from its UV points `from` at the parameter `t`, on along `along`, the
/// derivatives of its 3D and UV curves there. Both points lie inside their domains; each UV line
/// meets its domain's side within `reach` of parameter; the two surfaces' points there are within
/// `tol_3d` of each other; and the surfaces' normals at `from` are parallel within [`TOUCHING`].
/// `None` anywhere else: a trace that ends inside the domains then had another reason to stop.
#[allow(clippy::too_many_arguments)] // the two surfaces' data
fn side_ahead(
    k: &Kernel,
    srf1: &Surface,
    srf2: &Surface,
    tol_3d: f64,
    uv_domains: &[Extent2d; 2],
    from: [Point3; 2],
    along: [Vec3; 3],
    t: f64,
    start: bool,
    reach: f64,
) -> Result<Option<Target>> {
    let ([e1, e2], [_, d1, d2]) = (from, along);
    let [dom1, dom2] = uv_domains;
    if !(off_the_sides(e1, dom1) && off_the_sides(e2, dom2)) {
        return Ok(None);
    }
    // out of the curve
    let out = if start { -1.0 } else { 1.0 };
    let (Some((s1, step1)), Some((s2, step2))) = (
        first_side(e1, d1 * out, dom1),
        first_side(e2, d2 * out, dom2),
    ) else {
        return Ok(None);
    };
    if step1 > reach || step2 > reach {
        return Ok(None);
    }
    let uv = |p: Point3| Point2::new(p.x, p.y);
    let normal =
        |srf: &Surface, p: Point3| soft(srf.evaluate_normal(k, uv(p), Side::Left, Side::Left));
    let (Some(n1), Some(n2)) = (normal(srf1, e1)?, normal(srf2, e2)?) else {
        return Ok(None);
    };
    let sine = n1.cross(n2).length() / (n1.length() * n2.length());
    // (a sine that is not a number does not say that they touch)
    if sine.is_nan() || sine > TOUCHING {
        return Ok(None);
    }
    let (Some(p1), Some(p2)) = (
        soft(srf1.evaluate_point(k, uv(s1)))?,
        soft(srf2.evaluate_point(k, uv(s2)))?,
    ) else {
        return Ok(None);
    };
    let apart = p1.distance(p2);
    if apart.is_nan() || apart > tol_3d {
        return Ok(None);
    }
    Ok(Some(Target {
        t: t + out * step1.max(step2),
        ends: [p1, s1, s2],
        arriving: Some(along),
    }))
}

/// The end of crossing curve `ii` that `start` names where the trace missed a node on the side of
/// both faces by its last step: it turned sideways in its last short steps, so that the check
/// refuses one of the three curves as traced, or it stopped short of the side. The curves then run
/// one span to where the trace was heading on that side ([`side_ahead`]), or to the end it turned
/// onto where that finds none, arriving in the direction the last long span has. The span starts at
/// the nearest of the [`STATIONS_BACK`] stations before that long span's end from which it holds
/// ([`span_from`]). `None` where the end is neither, and where no station's span holds.
#[allow(clippy::too_many_arguments)] // the intersector's curve arrays
fn settled_end(
    k: &Kernel,
    srf1: &Surface,
    srf2: &Surface,
    tol_3d: f64,
    uv_domains: &[Extent2d; 2],
    (c3, u1, u2): (&Curve, &Curve, &Curve),
    ends: &[End],
    ii: usize,
    start: bool,
) -> Result<Option<(Curve, Curve, Curve, f64)>> {
    let (Some(p3), Some(q1), Some(q2)) = (pieces(c3)?, pieces(u1)?, pieces(u2)?) else {
        return Ok(None);
    };
    if p3.knots != q1.knots || p3.knots != q2.knots {
        return Ok(None);
    }
    let (Some(m), Some(t)) = (crawl_start(&p3.knots, start, 0), p3.end_knot(start)) else {
        return Ok(None);
    };
    let (Some(&t0), Some(&first), Some(&last)) =
        (p3.knots.get(m), p3.knots.first(), p3.knots.last())
    else {
        return Ok(None);
    };
    let (Some(e3), Some(e1), Some(e2)) = (p3.end(start), q1.end(start), q2.end(start)) else {
        return Ok(None);
    };
    let stopped_short = off_the_sides(e1, &uv_domains[0]) && off_the_sides(e2, &uv_domains[1]);
    if !stopped_short
        && (t0 == t
            || (passes(k, c3, None)? && passes(k, u1, Some(srf1))? && passes(k, u2, Some(srf2))?))
    {
        return Ok(None);
    }
    // where the last long span ends, and the direction it arrives in
    let (at1, d1) = point_and_tangent(k, u1, t0, start)?;
    let (at2, d2) = point_and_tangent(k, u2, t0, start)?;
    let along = [point_and_tangent(k, c3, t0, start)?.1, d1, d2];
    let reach = CRAWL_SHARE * (last - first);
    let ahead = side_ahead(
        k,
        srf1,
        srf2,
        tol_3d,
        uv_domains,
        [at1, at2],
        along,
        t0,
        start,
        reach,
    )?;
    let to = match ahead {
        Some(to) => to,
        None if stopped_short => return Ok(None),
        None => Target {
            t,
            ends: [e3, e1, e2],
            arriving: Some(along),
        },
    };
    let top = p3.knots.len() - 1;
    for back in 1..=STATIONS_BACK {
        // (a long span is kept beside the new one)
        let station = if start {
            Some(m + back).filter(|&m| m < top)
        } else {
            m.checked_sub(back).filter(|&m| m > 0)
        };
        let Some(station) = station else {
            break;
        };
        let made = span_from(
            k,
            srf1,
            srf2,
            tol_3d,
            (c3, u1, u2),
            [&p3, &q1, &q2],
            ends,
            ii,
            start,
            station,
            &to,
            false,
        );
        if let Some(made) = soft(made)?.flatten() {
            return Ok(Some(made));
        }
    }
    Ok(None)
}

/// The three curves of crossing curve `ii` (`pieces`: as [`Pieces`], on the same knots) with the
/// run at the end `start` names, from the station at knot `m` on, made one span to `to`, and the deviation
/// measured on it; `None` where the span leaves a surface by more than `tol_3d`, where the check
/// refuses a curve, or where it turns a pair of ends the caller keeps ([`NodeEnds::Paired`]).
#[allow(clippy::too_many_arguments)] // the intersector's curve arrays
fn span_from(
    k: &Kernel,
    srf1: &Surface,
    srf2: &Surface,
    tol_3d: f64,
    (c3, u1, u2): (&Curve, &Curve, &Curve),
    [p3, q1, q2]: [&Pieces; 3],
    ends: &[End],
    ii: usize,
    start: bool,
    m: usize,
    to: &Target,
    check_node_or_pole: bool,
) -> Result<Option<(Curve, Curve, Curve, f64)>> {
    let [end3, e1, e2] = to.ends;
    let [a3, a1, a2] = to.arriving.map_or([None; 3], |a| a.map(Some));
    let Some(&t0) = p3.knots.get(m) else {
        return Ok(None);
    };
    let (_, d3) = point_and_tangent(k, c3, t0, start)?;
    let (station1, d1) = point_and_tangent(k, u1, t0, start)?;
    let (station2, d2) = point_and_tangent(k, u2, t0, start)?;
    let same = 1e-9 * (1.0 + end3.length());
    let (e1, flat1) = branch_end(k, srf1, e1, station1, same)?;
    let (e2, flat2) = branch_end(k, srf2, e2, station2, same)?;
    let at_node = ends
        .iter()
        .any(|e| e.point.distance(end3) <= tol_3d && !(e.curve == ii && e.point == end3));
    let at_pole = flat1.is_some() || flat2.is_some();
    if check_node_or_pole && !at_node && !at_pole {
        return Ok(None);
    }
    let lone_pole = check_node_or_pole && !at_node;
    // Keep the traced curves untouched at a lone pole end whenever all three curves already
    // pass the check (#36079 review): only replace a crawl whose traced curves fail.
    if lone_pole && passes(k, c3, None)? && passes(k, u1, Some(srf1))? && passes(k, u2, Some(srf2))?
    {
        return Ok(None);
    }
    let (Some(n3), Some(n1), Some(n2)) = (
        with_end_span(p3, m, start, d3, end3, None, to.t, a3),
        with_end_span(q1, m, start, d1, e1, flat1, to.t, a1),
        with_end_span(q2, m, start, d2, e2, flat2, to.t, a2),
    ) else {
        return Ok(None);
    };
    let c3n = curve_of(3, &n3.knots, &n3.points)?;
    let turns_a_pair = !keeps_pairs(&End::of(k, &c3n, ii, start)?, ends, tol_3d);
    let readings = k.contact_readings();
    if turns_a_pair && readings.node_ends() == NodeEnds::Paired {
        return Ok(None);
    }
    let u1n = curve_of(2, &n1.knots, &n1.points)?;
    let u2n = curve_of(2, &n2.knots, &n2.points)?;
    let (lo, hi) = match (n3.knots.first(), n3.knots.last()) {
        (Some(&a), _) if start => (a, t0),
        (_, Some(&b)) if !start => (t0, b),
        _ => return Ok(None),
    };
    let worst = if lone_pole {
        // lone pole end (#36079): require a proved interval bound over the entire span on
        // both surfaces, never admitting a replacement on sampled points
        let (Some(h1), Some(h2)) = (new_span_uv_hull(&n1, start), new_span_uv_hull(&n2, start))
        else {
            return Ok(None);
        };
        let (Some(b1), Some(b2)) = (
            proved_span_gap_bound(k, srf1, &c3n, &u1n, [lo, hi], tol_3d, h1)?,
            proved_span_gap_bound(k, srf2, &c3n, &u2n, [lo, hi], tol_3d, h2)?,
        ) else {
            return Ok(None);
        };
        b1.max(b2)
    } else {
        // the new span measured: its 3D points on both surfaces' images of its UV points
        let mut worst = 0.0_f64;
        for s in 0..=SAMPLES {
            let t = lo + (hi - lo) * (s as f64) / (SAMPLES as f64);
            let p = c3n.evaluate_point(k, t)?;
            let a = u1n.evaluate_point(k, t)?;
            let b = u2n.evaluate_point(k, t)?;
            let (Some(sa), Some(sb)) = (
                soft(srf1.evaluate_point(k, Point2::new(a.x, a.y)))?,
                soft(srf2.evaluate_point(k, Point2::new(b.x, b.y)))?,
            ) else {
                return Ok(None);
            };
            worst = worst.max(p.distance(sa)).max(p.distance(sb));
        }
        worst
    };
    if worst.is_nan() || worst > tol_3d {
        return Ok(None);
    }
    if !passes(k, &c3n, None)? || !passes(k, &u1n, Some(srf1))? || !passes(k, &u2n, Some(srf2))? {
        return Ok(None);
    }
    if turns_a_pair {
        readings.note_pair_turned();
    }
    Ok(Some((c3n, u1n, u2n, worst)))
}

/// See the module docs: each crossing curve's ends at a node, their crawl replaced by one span
/// where that holds within `tol_3d` and passes the check. `deviations` grow to what the new
/// spans were measured at, where larger. A curve whose new end fails to build or measure for any
/// cause but cancellation stays as traced ([`soft`]): this step never fails an intersection.
///
/// # Errors
///
/// A cancellation.
#[allow(clippy::too_many_arguments)] // the intersector's curve arrays
pub(crate) fn end_at_nodes(
    k: &Kernel,
    srf1: &Surface,
    srf2: &Surface,
    tol_3d: f64,
    uv_domains: [Extent2d; 2],
    curves_3d: &mut [Curve],
    uv1_curves: &mut [Curve],
    uv2_curves: &mut [Curve],
    curve_types: &[TsectCurveType],
    deviations: &mut [f64],
) -> Result<()> {
    if !(tol_3d.is_finite() && tol_3d > 0.0) {
        return Ok(());
    }
    let crossing = |i: usize| {
        matches!(
            curve_types.get(i),
            Some(TsectCurveType::Crossing | TsectCurveType::NearTangent)
        )
    };
    // every crossing curve's two end points, to find the ends another curve meets (a curve
    // whose ends do not evaluate takes no part)
    let mut ends: Vec<End> = Vec::new();
    for (i, c) in curves_3d.iter().enumerate() {
        if !crossing(i) || !matches!(c.kind(), CurveKind::BSpline(_)) {
            continue;
        }
        if let (Some(a), Some(b)) = (
            soft(End::of(k, c, i, true))?,
            soft(End::of(k, c, i, false))?,
        ) {
            ends.extend([a, b]);
        }
    }
    for ii in 0..curves_3d.len() {
        if !crossing(ii) {
            continue;
        }
        for start in [true, false] {
            k.check_cancelled("intersect::node_ends")?;
            let (Some(c3), Some(u1), Some(u2)) =
                (curves_3d.get(ii), uv1_curves.get(ii), uv2_curves.get(ii))
            else {
                continue;
            };
            let curves = (c3, u1, u2);
            let mut made =
                soft(new_end(k, srf1, srf2, tol_3d, curves, &ends, ii, start))?.flatten();
            if made.is_none() {
                let made_end =
                    settled_end(k, srf1, srf2, tol_3d, &uv_domains, curves, &ends, ii, start);
                made = soft(made_end)?.flatten();
            }
            let Some((c3n, u1n, u2n, worst)) = made else {
                continue;
            };
            if let (Some(c), Some(a), Some(b), Some(d)) = (
                curves_3d.get_mut(ii),
                uv1_curves.get_mut(ii),
                uv2_curves.get_mut(ii),
                deviations.get_mut(ii),
            ) {
                *c = c3n;
                *a = u1n;
                *b = u2n;
                *d = d.max(worst);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::SolidError;

    /// #35763 review: the cleanup gives way on every error but a cancellation. An unported
    /// evaluation, a preparation a read-only solve asks for, or any other status leaves the
    /// traced curves (`None`), so the step never fails an intersection main completed; a
    /// cancellation (or a spent work budget) still goes up.
    #[test]
    fn the_node_end_step_gives_way_on_every_error_but_a_cancellation() {
        let unported = SolidError::Unported {
            upstream: "SmCurve::Evaluate",
            unit: "geom.curve",
        };
        let preparation = SolidError::PreparationRequired {
            operation: "a read-only solve",
        };
        let invalid = SolidError::invalid_input("intersect::node_ends", "a bad curve");
        for e in [unported, preparation, invalid] {
            let what = e.to_string();
            assert!(matches!(soft::<u8>(Err(e)), Ok(None)), "{what}");
        }
        assert!(matches!(soft(Ok(7_u8)), Ok(Some(7))));
        assert!(soft::<u8>(Err(SolidError::cancelled("a stop"))).is_err());
    }

    /// solidcraft#38458: a line in a face's domain meets the side its direction runs to first, on
    /// that side exactly; one that stands still meets none. A point is off the sides only by more
    /// than its rounding.
    #[test]
    fn a_line_in_a_domain_meets_the_side_ahead_of_it() {
        let dom = Extent2d::from_bounds(-1.0, 0.0, 3.0, 0.7);
        let from = Point3::new(1.0, 0.1, 0.0);
        let (at, step) = first_side(from, Vec3::new(0.5, -0.1, 0.0), &dom).unwrap();
        assert_eq!((at.y, step), (0.0, 1.0));
        assert!((at.x - 1.5).abs() < 1e-15);
        let (at, step) = first_side(from, Vec3::new(-4.0, 0.1, 0.0), &dom).unwrap();
        assert_eq!((at.x, step), (-1.0, 0.5));
        assert!(first_side(from, Vec3::ZERO, &dom).is_none());
        assert!(off_the_sides(from, &dom));
        assert!(!off_the_sides(at, &dom));
        assert!(!off_the_sides(Point3::new(1.0, 1e-14, 0.0), &dom));
    }

    /// #35763 review: a check that cannot run does not verify a curve, so the new curve is not
    /// taken on it (`false`); a check that ran gives its own answer, and a cancellation goes up.
    #[test]
    fn a_check_that_cannot_run_does_not_pass_a_curve() {
        let unported = SolidError::Unported {
            upstream: "SmBSplineCurve::AssertValid",
            unit: "nurbs.b_spline_curve",
        };
        assert!(!verified(Err(unported)).unwrap());
        assert!(!verified(Err(SolidError::PreparationRequired {
            operation: "a check"
        }))
        .unwrap());
        assert!(verified(Ok(true)).unwrap());
        assert!(!verified(Ok(false)).unwrap());
        assert!(verified(Err(SolidError::cancelled("a stop"))).is_err());
    }

    /// solidcraft#36869: at a node where two ends run on into each other, a new end keeps the
    /// pair (what [`NodeEnds::Paired`] asks): one of the two may not turn off the other, and a third end may not turn onto their
    /// line. A lone end may turn, also to meet another lone end (solidcore#3774: a trace whose
    /// last step points anywhere). An end elsewhere counts for nothing.
    #[test]
    fn a_new_end_leaves_the_pairs_at_a_node_as_they_were() {
        let end = |curve: usize, x: f64, degrees: f64| {
            let a = degrees.to_radians();
            End {
                curve,
                start: false,
                point: Point3::new(x, 0.0, 0.0),
                outward: Some(Vec3::new(
                    crate::math::det::cos(a),
                    crate::math::det::sin(a),
                    0.0,
                )),
            }
        };
        let tol = 1e-6;
        // 0 and 1 run on into each other; 2 and 3 are alone; 4 is elsewhere, opposite to 2
        let ends = [
            end(0, 0.0, 0.0),
            end(1, 0.0, 180.0),
            end(2, 0.0, 60.0),
            end(3, 0.0, 265.0),
            end(4, 1.0, 240.0),
        ];
        let keeps = |curve, degrees| keeps_pairs(&end(curve, 0.0, degrees), &ends, tol);
        assert!(keeps(0, 0.2) && keeps(1, 180.2));
        assert!(!keeps(0, 0.3) && !keeps(1, 160.0) && !keeps(0, 180.0));
        assert!(!keeps(2, 0.0) && !keeps(2, 180.0) && !keeps(3, 359.7));
        assert!(keeps(2, 60.0) && keeps(2, 85.0) && keeps(3, 240.0));
        // two that are 0.4 degrees off each other may turn by 0.05 each
        let loose = [end(0, 0.0, 0.0), end(1, 0.0, 180.4)];
        let keeps = |curve, degrees| keeps_pairs(&end(curve, 0.0, degrees), &loose, tol);
        assert!(keeps(0, -0.04) && keeps(1, 180.44));
        assert!(!keeps(0, -0.1) && !keeps(1, 180.5));
    }

    /// Issue #36079 review: lone pole spans are accepted only with a proved interval bound
    /// over the whole span, never on sampled points: a meridian lying on an extensible
    /// collapsed-pole offset surface is proved within `tol_3d`, while a cubic span whose
    /// endpoints agree with the surface but whose interior bulges past `tol_3d` is rejected.
    #[test]
    fn lone_pole_span_requires_proved_interval_bound_on_offset_surface() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::surface::offset_surface::OffsetSurface;

        let k = Kernel::default();
        // Parabolic cap of revolution-like patch on [0, 1] x [0, 1] with exact collapsed pole
        // at v = 1: B(u, v) = ((1 - v) * cos(u), (1 - v) * sin(u), 1 - (1 - v)^2) approximated
        // as a quadratic x quadratic non-rational B-spline with collapsed v = 1 row (0, 0, 1).
        let rows: Vec<Vec<CPoint>> = [
            [(1.0, 0.0, 0.0), (1.0, 0.0, 1.0), (0.0, 0.0, 1.0)],
            [(1.0, 1.0, 0.0), (1.0, 1.0, 1.0), (0.0, 0.0, 1.0)],
            [(0.0, 1.0, 0.0), (0.0, 1.0, 1.0), (0.0, 0.0, 1.0)],
        ]
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|(x, y, z)| CPoint::new(x, y, z, NOW))
                .collect()
        })
        .collect();
        let base = Surface::from(
            BSplineSurface::from_data(
                2,
                2,
                2,
                2,
                5,
                5,
                &rows,
                &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
        );
        let mut off = OffsetSurface::new(
            &k,
            -0.2,
            base,
            true,
            crate::surface::offset_surface::SS_UNKNOWN,
        )
        .unwrap();
        off.set_allow_extension(true);
        let srf = Surface::from(off);

        // Build a short meridian span near the pole v in [0.99, 1.0] at u = 0.0 (where the
        // offset meridian is smooth and lies within 1e-5 of its cubic Hermite span).
        let u0 = 0.0_f64;
        let v_lo = 0.99_f64;
        let v_hi = 1.0_f64;
        let p0 = srf.evaluate_point(&k, Point2::new(u0, v_lo)).unwrap();
        let p1 = srf.evaluate_point(&k, Point2::new(u0, v_hi)).unwrap();
        let h = 1e-6;
        let d0 = (srf.evaluate_point(&k, Point2::new(u0, v_lo + h)).unwrap() - p0) * (1.0 / h);
        let d1 = (p1 - srf.evaluate_point(&k, Point2::new(u0, v_hi - h)).unwrap()) * (1.0 / h);
        let dv = v_hi - v_lo;
        let good_c3 = curve_of(
            3,
            &[0.0, 1.0],
            &[p0, p0 + d0 * (dv / 3.0), p1 - d1 * (dv / 3.0), p1],
        )
        .unwrap();
        let uv_pts = [
            Point3::new(u0, v_lo, 0.0),
            Point3::new(u0, v_lo + dv / 3.0, 0.0),
            Point3::new(u0, v_lo + 2.0 * dv / 3.0, 0.0),
            Point3::new(u0, v_hi, 0.0),
        ];
        let uv = curve_of(2, &[0.0, 1.0], &uv_pts).unwrap();
        let hull = [u0, u0, v_lo, v_hi];
        let tol = 1e-4;
        let proved = proved_span_gap_bound(&k, &srf, &good_c3, &uv, [0.0, 1.0], tol, hull)
            .unwrap()
            .expect("meridian on extensible collapsed-pole offset must be proved");
        assert!(proved <= tol, "proved bound {proved} exceeded {tol}");

        // Perturb the interior Bezier control points by 1e-3 in z so endpoints still match
        // exactly while the midpoint bulges 7.5e-4 > tol: must be rejected.
        let bulge = Vec3::new(0.0, 0.0, 1e-3);
        let bad_c3 = curve_of(
            3,
            &[0.0, 1.0],
            &[
                p0,
                p0 + d0 * (dv / 3.0) + bulge,
                p1 - d1 * (dv / 3.0) + bulge,
                p1,
            ],
        )
        .unwrap();
        assert!(
            proved_span_gap_bound(&k, &srf, &bad_c3, &uv, [0.0, 1.0], tol, hull)
                .unwrap()
                .is_none(),
            "bulging lone pole span must be rejected by proved bound"
        );
    }

    /// Issue #36079 / #28777 review: a non-exact short boundary whose actual normal `+Z`
    /// opposes its derivative limit `-Z` (`S(u, v) = (1 + u f(v), v, 0)` with
    /// `f(v) = 2^-48 - 2^-23 v + 4 v^2`, offset by `+1`) must NEVER fall back to the limit
    /// normal: `detect_net_pole` rejects it and `proved_span_gap_bound` refuses both a bogus
    /// curve placed on the wrong `-Z` (`z = -1`) side and any unenclosed span touching `v = 0`
    /// where `|B_u x B_v| < EFF_ZERO`, while proving a true `+Z` span away from `v = 0`.
    #[test]
    fn non_exact_short_boundary_never_uses_limit_normal() {
        use crate::math::det;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::surface::offset_surface::OffsetSurface;

        let k = Kernel::default();
        let (a, b, c) = (det::powi(2.0_f64, -48), -(det::powi(2.0_f64, -23)), 4.0);
        let f = [a, a + 0.5 * b, a + b + c];
        let y = [0.0, 0.5, 1.0];
        let rows = vec![
            (0..3).map(|j| CPoint::new(1.0, y[j], 0.0, NOW)).collect(),
            (0..3)
                .map(|j| CPoint::new(1.0 + f[j], y[j], 0.0, NOW))
                .collect(),
        ];
        let base_bs = BSplineSurface::from_data(
            1,
            2,
            1,
            2,
            3,
            5,
            &rows,
            &[0.0, 0.0, 1.0, 1.0],
            &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let net = Nurbs::of(&base_bs).unwrap();
        assert!(
            detect_net_pole(&net).is_none(),
            "non-exact short boundary must not be classified as an exact collapsed pole"
        );

        let mut off = OffsetSurface::new(
            &k,
            1.0,
            Surface::from(base_bs),
            true,
            crate::surface::offset_surface::SS_UNKNOWN,
        )
        .unwrap();
        off.set_allow_extension(true);
        let srf = Surface::from(off);

        let line_c3 = |v0: f64, v1: f64, z: f64| {
            let dv = v1 - v0;
            curve_of(
                3,
                &[0.0, 1.0],
                &[
                    Point3::new(1.0, v0, z),
                    Point3::new(1.0, v0 + dv / 3.0, z),
                    Point3::new(1.0, v0 + 2.0 * dv / 3.0, z),
                    Point3::new(1.0, v1, z),
                ],
            )
            .unwrap()
        };
        let line_uv = |v0: f64, v1: f64| {
            let dv = v1 - v0;
            curve_of(
                2,
                &[0.0, 1.0],
                &[
                    Point3::new(0.0, v0, 0.0),
                    Point3::new(0.0, v0 + dv / 3.0, 0.0),
                    Point3::new(0.0, v0 + 2.0 * dv / 3.0, 0.0),
                    Point3::new(0.0, v1, 0.0),
                ],
            )
            .unwrap()
        };

        let tol = 1e-4;
        // Touching v = 0 on the bogus `-Z` limit side (`z = -1`): must be rejected.
        let uv_near = line_uv(0.0, 1e-6);
        let wrong_z = line_c3(0.0, 1e-6, -1.0);
        assert!(
            proved_span_gap_bound(
                &k,
                &srf,
                &wrong_z,
                &uv_near,
                [0.0, 1.0],
                tol,
                [0.0, 0.0, 0.0, 1e-6]
            )
            .unwrap()
            .is_none(),
            "wrong -Z limit side on non-exact short boundary must be rejected"
        );
        // Touching v = 0 on the `+Z` side where `|B_u x B_v| = 2^-48 < EFF_ZERO`: also rejected
        // because the actual normal cannot be proved nonzero above EFF_ZERO without fallback.
        let right_z_near = line_c3(0.0, 1e-6, 1.0);
        assert!(
            proved_span_gap_bound(
                &k,
                &srf,
                &right_z_near,
                &uv_near,
                [0.0, 1.0],
                tol,
                [0.0, 0.0, 0.0, 1e-6]
            )
            .unwrap()
            .is_none(),
            "unenclosed non-exact short boundary touching v = 0 must be rejected"
        );
        // Strictly away from v = 0 (`v in [0.1, 0.2]`, `|B_u x B_v| >= 0.04 >> EFF_ZERO`):
        // actual `+Z` normal is enclosed, so `z = +1` is proved and `z = -1` is rejected.
        let uv_far = line_uv(0.1, 0.2);
        let right_z_far = line_c3(0.1, 0.2, 1.0);
        let wrong_z_far = line_c3(0.1, 0.2, -1.0);
        let proved = proved_span_gap_bound(
            &k,
            &srf,
            &right_z_far,
            &uv_far,
            [0.0, 1.0],
            tol,
            [0.0, 0.0, 0.1, 0.2],
        )
        .unwrap()
        .expect("actual +Z normal away from v = 0 must be proved");
        assert!(proved <= tol);
        assert!(
            proved_span_gap_bound(
                &k,
                &srf,
                &wrong_z_far,
                &uv_far,
                [0.0, 1.0],
                tol,
                [0.0, 0.0, 0.1, 0.2],
            )
            .unwrap()
            .is_none(),
            "wrong -Z curve away from v = 0 must be rejected"
        );
    }

    /// Issue #36079 review: a non-collapsed rational boundary whose `(-cc).mul_add(w, pc)`
    /// underflows to `-0.0` (e.g. `cc = 2^-60`, `w = 2^-1022`, `pc = 0`) must still be
    /// rejected by `detect_net_pole`, while exact rational collapses (even with tiny weights)
    /// are recognised.
    #[test]
    fn rational_pole_check_never_underflows_on_tiny_weights() {
        use crate::math::det;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;

        let cc = det::powi(2.0_f64, -60);
        let w_tiny = det::powi(2.0_f64, -1022);
        // Confirm the naive fma check would have underflowed to 0.0, whereas exact_ratio_equal
        // detects the non-zero exact residual.
        assert_eq!((-cc).mul_add(w_tiny, 0.0), 0.0);
        assert!(!exact_ratio_equal(0.0, w_tiny, cc, 1.0));
        assert!(!exact_ratio_equal(
            det::powi(2.0_f64, -1000),
            w_tiny,
            det::powi(2.0_f64, -999),
            w_tiny,
        ));
        assert!(exact_ratio_equal(0.75, 0.75, 3.0, 3.0));
        assert!(exact_ratio_equal(w_tiny, w_tiny, 1.0, 1.0));

        // Build a rational bilinear patch whose v = 1 boundary has (cc, 0, 1, w=1) at u=0 and
        // (0, 0, w_tiny, w=w_tiny) at u=1: Euclidean points are (2^-60, 0, 1) and (0, 0, 1),
        // so v = 1 is NOT collapsed.
        let rows = vec![
            vec![
                CPoint::new(1.0, 0.0, 0.0, 1.0),
                CPoint::new(cc, 0.0, 1.0, 1.0),
            ],
            vec![
                CPoint::new(0.0, 1.0, 0.0, 1.0),
                CPoint::new(0.0, 0.0, w_tiny, w_tiny),
            ],
        ];
        let bs = BSplineSurface::from_data(
            1,
            1,
            1,
            1,
            3,
            3,
            &rows,
            &[0.0, 0.0, 1.0, 1.0],
            &[0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let net = Nurbs::of(&bs).unwrap();
        assert!(
            detect_net_pole(&net).is_none(),
            "non-collapsed rational boundary with tiny weight must not be classified as a pole"
        );
    }
}
