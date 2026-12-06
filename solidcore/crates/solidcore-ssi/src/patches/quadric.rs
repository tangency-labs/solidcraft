//! Closed forms for pairs of quadrics: where both patches lie on surfaces of a
//! pair solved here, the surfaces' intersection is computed exactly, as a
//! conic, then clipped to the patches' domains. Nothing is traced or
//! subdivided.
//!
//! A plane and a sphere meet in the circle about the foot of the sphere's
//! center, of radius r = √((R − |d|)(R + |d|)) for the center's distance d from
//! the plane. Where R and |d| are close their difference is exact (Sterbenz),
//! so a loop of radius 1e-7 on a unit sphere cut 5e-15 below its pole keeps
//! its radius to rounding, where the field path's g = `f_S`(P), whose minimum is
//! −1e-14 of a field of size 1, reads as rounding there and gives a point
//! (ssi-corpus c7_tiny_loop_sphere_1e-7). d is a compensated dot product, so a
//! tilted plane cuts as exactly.
//!
//! A plane and a B-spline patch whose exact implicit form has degree 2
//! (`algebraic`; fitted here when the patch is of degree 2 at most) meet in the
//! conic of the form restricted to the plane. Where that conic's quadratic part
//! is definite it is an ellipse about its center, and its size comes from the
//! form's value there, one evaluation told from the rounding by the form's own
//! bound: a paraboloid cut 1e-14 above its apex keeps its loop of radius 1e-7
//! (ssi-corpus c7_tiny_loop_parab_1e-7). Other conics are left to the field path.
//!
//! Points of a curve are placed on each patch by inversion (`invert::Side`),
//! and each patch's domain clips it by parameters, never by distance.

use std::f64::consts::{PI, TAU};

use crate::patches::algebraic::{Algebraic, Fitter};
use crate::patches::field::{casteljau, roots, split1, Bern, Field};
use crate::patches::geom3::{Frame, V3 as Exact3};
use crate::patches::intersect::{Arc, Curve, CurveKind, CurvePoint, Param};
use crate::patches::invert::Side;
use crate::patches::patch::Patch;
use crate::patches::piece::{add, cross, curve_at, dot, norm, scale, sub, Piece, H, V3};
use crate::patches::surface3::Surf;
use crate::patches::Error;
use solidcore::math::det;

/// What the closed forms take from the run.
pub(crate) struct Settings {
    /// The gap below which surfaces apart still touch.
    pub contact: f64,
    pub max_step: f64,
    pub max_turn: f64,
}

/// What a pair comes to.
#[derive(Default)]
pub(crate) struct Closed {
    /// Arcs a patch's boundary cut, oriented along nA × nB, to be joined with
    /// the other pairs' arcs.
    pub arcs: Vec<Arc>,
    /// Closed curves wholly inside both patches, finished: a loop smaller than
    /// the link would not survive joining (all its points within the link of
    /// its first, it reads as a curve of no length).
    pub loops: Vec<Curve>,
    /// Points where the surfaces touch.
    pub touches: Vec<CurvePoint>,
}

/// Parameter margin still inside a domain, as the field path counts it.
const INSIDE: f64 = -1e-12;

/// The closed form for patches a and b, with their implicit forms `fa` and
/// `fb`, when their surfaces are a pair solved here; None otherwise. `pa` and
/// `pb` are their Bézier pieces.
#[allow(clippy::too_many_arguments)]
pub(crate) fn pair(
    a: &Patch,
    ia: usize,
    fa: Option<Field>,
    pa: &[Piece],
    b: &Patch,
    ib: usize,
    fb: Option<Field>,
    pb: &[Piece],
    settings: &Settings,
) -> Result<Option<Closed>, Error> {
    let meet = match (&a.analytic, &b.analytic) {
        (Some(Surf::Plane { f }), Some(Surf::Sphere { f: s, r }))
        | (Some(Surf::Sphere { f: s, r }), Some(Surf::Plane { f })) => {
            Some(plane_sphere(f, s.o, *r, settings.contact))
        }
        (Some(Surf::Plane { f }), None) => match quadric_form(b, ib, fb) {
            Some(form) => plane_quadric(f, &form, settings.contact),
            None => return Ok(None),
        },
        (None, Some(Surf::Plane { f })) => match quadric_form(a, ia, fa) {
            Some(form) => plane_quadric(f, &form, settings.contact),
            None => return Ok(None),
        },
        _ => return Ok(None),
    };
    let Some(meet) = meet else {
        return Ok(None);
    };
    let sides = [
        Side::with_pieces(a, ia, pa.to_vec())?,
        Side::with_pieces(b, ib, pb.to_vec())?,
    ];
    let mut closed = Closed::default();
    match meet {
        Meet::Apart => {}
        Meet::Touch(p) => closed.touches.extend(touch(&sides, p)),
        Meet::Ellipse(c) => clip(&c, &sides, settings, &mut closed),
    }
    Ok(Some(closed))
}

/// The patch's implicit form of degree 2: the one it has, or fitted when the
/// patch is of degree 2 at most and curved (a plane's form is of degree 1).
fn quadric_form(patch: &Patch, index: usize, field: Option<Field>) -> Option<Algebraic> {
    match field {
        Some(Field::Algebraic(form)) => (form.degree == 2).then(|| form.clone()),
        Some(Field::Analytic(_) | Field::Local(..)) => None,
        None => {
            if patch.u_degree.max(patch.v_degree) != 2 {
                return None;
            }
            let mut fitter = Fitter::new(patch, index)?;
            (0..2)
                .find_map(|_| if fitter.open() { fitter.next() } else { None })
                .filter(|form| form.degree == 2)
        }
    }
}

/// How two surfaces meet.
enum Meet {
    Apart,
    Touch(V3),
    Ellipse(Ellipse),
}

/// center + r1 cos t e1 + r2 sin t e2, for unit, orthogonal e1 and e2.
struct Ellipse {
    center: V3,
    e1: V3,
    e2: V3,
    r1: f64,
    r2: f64,
}

impl Ellipse {
    fn at(&self, t: f64) -> V3 {
        let (s, c) = det::sin_cos(t);
        add(
            self.center,
            add(scale(self.e1, self.r1 * c), scale(self.e2, self.r2 * s)),
        )
    }
}

/// A plane and the sphere of radius r about `center`. Apart by less than
/// `contact`, or crossing by less than the rounding of d, they touch.
fn plane_sphere(plane: &Frame, center: Exact3, r: f64, contact: f64) -> Meet {
    let z = plane.z;
    // c − o split exactly into a difference and its error, both dotted with
    // the normal: d to the rounding of its last operation.
    let parts = [
        two_sum(center.x, -plane.o.x),
        two_sum(center.y, -plane.o.y),
        two_sum(center.z, -plane.o.z),
    ];
    let d = dot2(
        &[
            parts[0].0, parts[1].0, parts[2].0, parts[0].1, parts[1].1, parts[2].1,
        ],
        &[z.x, z.y, z.z, z.x, z.y, z.z],
    );
    let gap = r - d.abs();
    let band = 4.0 * f64::EPSILON * r.max(d.abs());
    if gap < -contact.max(band) {
        return Meet::Apart;
    }
    let foot = center - z * d;
    if gap <= band {
        // Halfway between the plane's point and the sphere's.
        let sphere = center - z * (r * d.signum());
        return Meet::Touch(arr((foot + sphere) * 0.5));
    }
    let radius = (gap * (r + d.abs())).sqrt();
    Meet::Ellipse(Ellipse {
        center: arr(foot),
        e1: arr(plane.x),
        e2: arr(plane.y()),
        r1: radius,
        r2: radius,
    })
}

/// A plane and a form of degree 2, when the form restricted to the plane is
/// definite (an ellipse, a point, or nothing); None for other conics.
///
/// On the plane o + s e1 + t e2 the form is [s t] K [s t]^T + 2 k · (s, t) +
/// q0. Its center (s, t) = −K⁻¹ k is a critical point, so an error there moves
/// the value only to second order, and the value is the form's own at that
/// point: its rounding (16 ulps of its terms' size, for ten terms of degree 2
/// at most) and its error on the patch (`Algebraic::residual`) bound it.
fn plane_quadric(plane: &Frame, form: &Algebraic, contact: f64) -> Option<Meet> {
    let q = form.quadric()?;
    let o = arr(plane.o);
    let (e1, e2) = (arr(plane.x), arr(plane.y()));
    let local = |v: V3| scale(v, 1.0 / q.length);
    let (p0, a, b) = (local(sub(o, q.center)), local(e1), local(e2));
    let mv = |v: V3| q.m.map(|row| dot(row, v));
    let (ma, mb) = (mv(a), mv(b));
    let lin = add(mv(p0), q.w);
    let mut k = [[dot(a, ma), dot(a, mb)], [dot(b, ma), dot(b, mb)]];
    let mut l = [dot(a, lin), dot(b, lin)];
    let det = k[0][0] * k[1][1] - k[0][1] * k[1][0];
    let size = k[0][0].abs().max(k[1][1].abs()).max(k[0][1].abs());
    if !(det > 1e-12 * size * size) {
        return None;
    }
    // K positive definite from here on, the form's sign with it.
    let sign = k[0][0].signum();
    for row in &mut k {
        row[0] *= sign;
        row[1] *= sign;
    }
    l = [l[0] * sign, l[1] * sign];
    let s = -(k[1][1] * l[0] - k[0][1] * l[1]) / det;
    let t = -(k[0][0] * l[1] - k[1][0] * l[0]) / det;
    let center = add(o, add(scale(e1, s), scale(e2, t)));
    let (f, grad, terms) = form.value(center);
    let value = sign * f;
    let band = (16.0 * f64::EPSILON + form.residual) * terms;
    if value > band {
        // Apart, unless by less than `contact` (to first order, the gap is
        // the value over the gradient, normal to the plane at the center).
        let g = norm(grad);
        return Some(if g > 0.0 && value / g <= contact {
            Meet::Touch(center)
        } else {
            Meet::Apart
        });
    }
    if value >= -band {
        let foot = form.foot(center);
        return Some(Meet::Touch(scale(add(center, foot), 0.5)));
    }
    // The axes: K's eigenvectors, at √(−value / λ) along each.
    let half = 0.5 * (k[0][0] - k[1][1]);
    let root = (half * half + k[0][1] * k[1][0]).sqrt();
    let mean = 0.5 * (k[0][0] + k[1][1]);
    // The smaller as det / λ1, which mean − root would cancel.
    let l1 = mean + root;
    let l2 = det / l1;
    let angle = 0.5 * det::atan2(2.0 * k[0][1], k[0][0] - k[1][1]);
    let (sn, cs) = det::sin_cos(angle);
    Some(Meet::Ellipse(Ellipse {
        center,
        e1: add(scale(e1, cs), scale(e2, sn)),
        e2: add(scale(e1, -sn), scale(e2, cs)),
        r1: (-value / l1).sqrt(),
        r2: (-value / l2).sqrt(),
    }))
}

fn arr(v: Exact3) -> V3 {
    [v.x, v.y, v.z]
}

/// a + b and its rounding error (Knuth's two-sum).
fn two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    let z = s - a;
    (s, (a - (s - z)) + (b - z))
}

/// Σ `x_i` `y_i` as if in twice the precision, rounded once (Ogita, Rump and
/// Oishi's Dot2, with fused products).
fn dot2(x: &[f64], y: &[f64]) -> f64 {
    let (mut p, mut s) = (0.0_f64, 0.0_f64);
    for (&a, &b) in x.iter().zip(y) {
        let h = a * b;
        let (q, e) = two_sum(p, h);
        p = q;
        s += e + a.mul_add(b, -h);
    }
    p + s
}

/// p's parameters on both patches, and the smaller of their margins inside the
/// domains. Parameters past a collapsed edge that name the same point are
/// clamped onto it.
fn place(
    sides: &[Side; 2],
    p: V3,
    hints: [Option<(f64, f64)>; 2],
) -> Option<([(f64, f64); 2], f64)> {
    let mut uv = [(0.0, 0.0); 2];
    let mut margin = f64::INFINITY;
    for ((side, hint), slot) in sides.iter().zip(hints).zip(&mut uv) {
        let mut q = side.place(p, hint)?;
        let mut m = side.margin(q, 0.0);
        if m < INSIDE {
            if let Some(c) = side.clamped(p, q) {
                (q, m) = (c, 0.0);
            }
        }
        *slot = q;
        margin = margin.min(m);
    }
    Some((uv, margin))
}

fn point(sides: &[Side; 2], p: V3, uv: [(f64, f64); 2]) -> CurvePoint {
    let param = |side: &Side, (u, v): (f64, f64)| Param {
        patch: side.index,
        u,
        v,
    };
    let [side_a, side_b] = sides;
    let [uv_a, uv_b] = uv;
    CurvePoint {
        p,
        a: param(side_a, uv_a),
        b: param(side_b, uv_b),
    }
}

fn hints(q: &CurvePoint) -> [Option<(f64, f64)>; 2] {
    [Some((q.a.u, q.a.v)), Some((q.b.u, q.b.v))]
}

/// The touch point, when it is on both patches.
fn touch(sides: &[Side; 2], p: V3) -> Option<CurvePoint> {
    let (uv, margin) = place(sides, p, [None, None])?;
    (margin >= INSIDE).then(|| point(sides, p, uv))
}

fn wrap_angle(t: f64) -> f64 {
    let w = t.rem_euclid(TAU);
    if !w.is_finite() || w >= TAU {
        0.0
    } else {
        w
    }
}

/// All angles `t` in `[0, TAU)` where the ellipse meets the plane `(origin, normal)`,
/// scaling `(A, B, C)` first and solving `A cos t + B sin t = C` with compensated
/// arithmetic and `atan2` so grazing arcs retain full precision.
fn ellipse_plane_events(c: &Ellipse, origin: V3, normal: V3, events: &mut Vec<f64>) {
    let a = c.r1 * dot2(&normal, &c.e1);
    let b = c.r2 * dot2(&normal, &c.e2);
    let parts = [
        two_sum(c.center[0], -origin[0]),
        two_sum(c.center[1], -origin[1]),
        two_sum(c.center[2], -origin[2]),
    ];
    let rhs = -dot2(
        &[
            parts[0].0, parts[1].0, parts[2].0, parts[0].1, parts[1].1, parts[2].1,
        ],
        &[
            normal[0], normal[1], normal[2], normal[0], normal[1], normal[2],
        ],
    );
    let scale = a.abs().max(b.abs()).max(rhs.abs());
    if !(scale > 0.0) {
        return;
    }
    let inv = 1.0 / scale;
    let (sa, sb, sc) = (a * inv, b * inv, rhs * inv);
    let r = det::hypot(sa, sb);
    if !(r > 64.0 * f64::EPSILON) {
        // Plane parallel to the ellipse's plane: constant sign (or identically zero).
        return;
    }
    let phi = det::atan2(sb, sa);
    let disc = dot2(&[sa, sb, -sc], &[sa, sb, sc]);
    let band = 16.0 * f64::EPSILON * (sa * sa + sb * sb + sc * sc);
    if disc < -band {
        return;
    }
    if disc > 0.0 {
        let s = disc.sqrt();
        if sc >= 0.0 {
            let delta = det::atan2(s, sc);
            events.push(wrap_angle(phi - delta));
            events.push(wrap_angle(phi + delta));
        } else {
            let eps = det::atan2(s, -sc);
            let center = phi + PI;
            events.push(wrap_angle(center - eps));
            events.push(wrap_angle(center + eps));
        }
    }
    if disc.abs() <= band {
        events.push(wrap_angle(if sc >= 0.0 { phi } else { phi + PI }));
    }
}

fn single_sign_change(b: &[f64]) -> bool {
    let changes = b
        .windows(2)
        .filter(|w| matches!(w, [x, y] if (*x > 0.0) != (*y > 0.0)))
        .count();
    let pos = |x: Option<&f64>| x.is_some_and(|&v| v > 0.0);
    changes == 1 && pos(b.first()) != pos(b.last())
}

fn bisect_bern1(b: &[f64]) -> f64 {
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    let f0 = casteljau(b, 0.0);
    for _ in 0..80 {
        let mid = 0.5 * (lo + hi);
        if (casteljau(b, mid) > 0.0) == (f0 > 0.0) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

/// All angles `t` in `[0, TAU)` where a rational Bézier boundary curve meets
/// the ellipse, solved as certified common 1D Bernstein roots of the plane
/// pullback `h(τ) = n_ell · (X(τ) - o W(τ)) = 0` and the conic pullback
/// `g_ell(τ) = u(τ)² + v(τ)² - w(τ)² = 0`.
fn ellipse_edge_events(c: &Ellipse, edge: &[H], events: &mut Vec<f64>) {
    if edge.len() < 2 {
        return;
    }
    let deg = edge.len() - 1;
    let n_ell = cross(c.e1, c.e2);
    let o_mag = c.center[0].abs() + c.center[1].abs() + c.center[2].abs();
    let mut h_poly = Vec::with_capacity(edge.len());
    let mut h_scale = 0.0_f64;
    let (mut uc, mut vc, mut wc) = (
        Vec::with_capacity(edge.len()),
        Vec::with_capacity(edge.len()),
        Vec::with_capacity(edge.len()),
    );
    for pt in edge {
        let d = [
            pt[0] - c.center[0] * pt[3],
            pt[1] - c.center[1] * pt[3],
            pt[2] - c.center[2] * pt[3],
        ];
        h_poly.push(dot(n_ell, d));
        let term = pt[0].abs() + pt[1].abs() + pt[2].abs() + o_mag * pt[3].abs();
        h_scale = h_scale.max(term);
        uc.push(dot(c.e1, d) / c.r1);
        vc.push(dot(c.e2, d) / c.r2);
        wc.push(pt[3]);
    }
    let h_err = 64.0 * f64::EPSILON * h_scale.max(f64::MIN_POSITIVE);
    let u_b = Bern {
        du: deg,
        dv: 0,
        c: uc,
    };
    let v_b = Bern {
        du: deg,
        dv: 0,
        c: vc,
    };
    let w_b = Bern {
        du: deg,
        dv: 0,
        c: wc,
    };
    let g_ell = Bern::sum(&[
        (1.0, &u_b.mul(&u_b)),
        (1.0, &v_b.mul(&v_b)),
        (-1.0, &w_b.mul(&w_b)),
    ]);
    let g_scale = (u_b.max_abs() * u_b.max_abs())
        .max(v_b.max_abs() * v_b.max_abs())
        .max(w_b.max_abs() * w_b.max_abs())
        .max(f64::MIN_POSITIVE);
    let g_err = 64.0 * f64::EPSILON * g_scale;

    let push_angle = |tau: f64, out: &mut Vec<f64>| {
        let p = curve_at(edge, tau).0;
        let d = sub(p, c.center);
        let (u, v) = (dot(d, c.e1) / c.r1, dot(d, c.e2) / c.r2);
        if u.is_finite() && v.is_finite() && (u != 0.0 || v != 0.0) {
            out.push(wrap_angle(det::atan2(v, u)));
        }
    };

    if h_poly.iter().all(|&x| x == 0.0) {
        if let Some(taus) = roots(&g_ell.c, g_err) {
            for tau in taus {
                push_angle(tau, events);
            }
        }
    } else if g_ell.c.iter().all(|&x| x == 0.0) {
        if let Some(taus) = roots(&h_poly, h_err) {
            for tau in taus {
                push_angle(tau, events);
            }
        }
    } else {
        let mut stack = vec![(h_poly.clone(), g_ell.c.clone(), 0.0_f64, 1.0_f64, 0usize)];
        let mut budget = 4096usize;
        while let Some((hb, gb, t0, t1, depth)) = stack.pop() {
            let h_clear = hb.iter().all(|&x| x > h_err) || hb.iter().all(|&x| x < -h_err);
            let g_clear = gb.iter().all(|&x| x > g_err) || gb.iter().all(|&x| x < -g_err);
            if h_clear || g_clear {
                continue;
            }
            if single_sign_change(&hb) {
                let loc = bisect_bern1(&hb);
                let g_tol =
                    g_err.max(64.0 * f64::EPSILON * gb.iter().fold(0.0_f64, |m, x| m.max(x.abs())));
                if casteljau(&gb, loc).abs() <= g_tol {
                    push_angle(t0 + loc * (t1 - t0), events);
                }
                continue;
            }
            if single_sign_change(&gb) {
                let loc = bisect_bern1(&gb);
                let h_tol =
                    h_err.max(64.0 * f64::EPSILON * hb.iter().fold(0.0_f64, |m, x| m.max(x.abs())));
                if casteljau(&hb, loc).abs() <= h_tol {
                    push_angle(t0 + loc * (t1 - t0), events);
                }
                continue;
            }
            if depth >= 48 || (t1 - t0) <= 1e-13 || budget == 0 {
                push_angle(t0, events);
                push_angle(0.5 * (t0 + t1), events);
                push_angle(t1, events);
                continue;
            }
            budget -= 1;
            let tm = 0.5 * (t0 + t1);
            let (hl, hr) = split1(&hb);
            let (gl, gr) = split1(&gb);
            stack.push((hr, gr, tm, t1, depth + 1));
            stack.push((hl, gl, t0, tm, depth + 1));
        }
    }

    for tau in [0.0, 1.0] {
        if casteljau(&h_poly, tau).abs() <= h_err && casteljau(&g_ell.c, tau).abs() <= g_err {
            push_angle(tau, events);
        }
    }
}

/// The ellipse's arcs inside both patches: partitioned at every exact boundary
/// crossing or tangency event of both patches, classified on open sub-intervals
/// with fresh inversions, merged across interior tangencies/superset hits, and
/// sampled only on inside runs.
fn clip(c: &Ellipse, sides: &[Side; 2], settings: &Settings, out: &mut Closed) {
    let (long, short) = (c.r1.max(c.r2), c.r1.min(c.r2));
    let full_n = (TAU * (long / short) / settings.max_turn)
        .max(TAU * long / settings.max_step)
        .clamp(16.0, 4096.0)
        .ceil() as usize;

    let mut events = Vec::new();
    for side in sides {
        let carriers = side.boundary_carriers();
        for &(origin, normal) in &carriers.planes {
            ellipse_plane_events(c, origin, normal, &mut events);
        }
        for edge in &carriers.edges {
            ellipse_edge_events(c, edge, &mut events);
        }
    }
    events.sort_by(f64::total_cmp);
    events.dedup_by(|a, b| (*a - *b).abs() <= 4.0 * f64::EPSILON);
    if events.len() > 1 {
        if let (Some(&first), Some(&last)) = (events.first(), events.last()) {
            if TAU - last + first <= 4.0 * f64::EPSILON {
                events.pop();
            }
        }
    }

    let emit_full_loop = |out: &mut Closed| {
        let mut hint = [None, None];
        let mut points: Vec<CurvePoint> = Vec::with_capacity(full_n);
        for k in 0..full_n {
            let p = c.at(TAU * k as f64 / full_n as f64);
            let placed = place(sides, p, hint)
                .filter(|(_, m)| *m >= INSIDE)
                .or_else(|| place(sides, p, [None, None]));
            if let Some((uv, m)) = placed {
                if m >= INSIDE {
                    hint = [Some(uv[0]), Some(uv[1])];
                    points.push(point(sides, p, uv));
                }
            }
        }
        if points.len() > 1 {
            orient(sides, &mut points);
            out.loops.push(Curve {
                closed: true,
                kind: CurveKind::Crossing,
                points,
            });
        }
    };

    if events.is_empty() {
        let probe =
            place(sides, c.at(0.0), [None, None]).or_else(|| place(sides, c.at(1.0), [None, None]));
        if probe.is_some_and(|(_, m)| m >= INSIDE) {
            emit_full_loop(out);
        }
        return;
    }

    let m = events.len();
    let mut intervals: Vec<(f64, f64, bool)> = Vec::with_capacity(m);
    for k in 0..m {
        let Some(&t0) = events.get(k) else {
            continue;
        };
        let t1 = if k + 1 < m {
            events.get(k + 1).copied().unwrap_or(t0)
        } else {
            events.first().copied().unwrap_or(0.0) + TAU
        };
        let mid = 0.5 * (t0 + t1);
        let is_in =
            place(sides, c.at(mid), [None, None]).is_some_and(|(_, margin)| margin >= INSIDE);
        intervals.push((t0, t1, is_in));
    }

    if intervals.iter().all(|&(_, _, is_in)| is_in) {
        emit_full_loop(out);
        return;
    }
    let Some(first_out) = intervals.iter().position(|&(_, _, is_in)| !is_in) else {
        return;
    };

    // Merge consecutive inside intervals cyclically starting after an outside interval.
    let mut runs: Vec<(f64, f64)> = Vec::new();
    let mut current: Option<(f64, f64)> = None;
    for offset in 1..=m {
        let Some(&(t0, t1, is_in)) = intervals.get((first_out + offset) % m) else {
            continue;
        };
        let span = t1 - t0;
        if is_in {
            current = match current {
                Some((start, end)) => Some((start, end + span)),
                None => Some((t0, t0 + span)),
            };
        } else if let Some(run) = current.take() {
            runs.push(run);
        }
    }
    if let Some(run) = current.take() {
        runs.push(run);
    }

    for (t_start, t_end) in runs {
        let span = t_end - t_start;
        if !(span > 0.0) {
            continue;
        }
        let steps = (span * (long / short) / settings.max_turn)
            .max(span * long / settings.max_step)
            .clamp(2.0, 4096.0)
            .ceil() as usize;
        let mut hint = [None, None];
        let mut mid_pts: Vec<(f64, CurvePoint)> = Vec::with_capacity(steps);
        for i in 1..steps {
            let ti = t_start + span * (i as f64 / steps as f64);
            let p = c.at(ti);
            let placed = place(sides, p, hint)
                .filter(|(_, margin)| *margin >= INSIDE)
                .or_else(|| place(sides, p, [None, None]));
            if let Some((uv, margin)) = placed {
                if margin >= INSIDE {
                    hint = [Some(uv[0]), Some(uv[1])];
                    mid_pts.push((ti, point(sides, p, uv)));
                }
            }
        }
        if mid_pts.is_empty() {
            let tm = 0.5 * (t_start + t_end);
            let p = c.at(tm);
            if let Some((uv, margin)) = place(sides, p, [None, None]) {
                if margin >= INSIDE {
                    mid_pts.push((tm, point(sides, p, uv)));
                }
            }
        }
        let Some(&(first_t, first_q)) = mid_pts.first() else {
            continue;
        };
        let Some(&(last_t, last_q)) = mid_pts.last() else {
            continue;
        };
        let start_p = c.at(t_start);
        let start_pt = place(sides, start_p, [None, None])
            .filter(|(_, margin)| *margin >= INSIDE)
            .map(|(uv, _)| point(sides, start_p, uv))
            .or_else(|| boundary(c, sides, first_t, t_start, hints(&first_q)));
        let end_p = c.at(t_end);
        let end_pt = place(sides, end_p, hints(&last_q))
            .filter(|(_, margin)| *margin >= INSIDE)
            .or_else(|| place(sides, end_p, [None, None]).filter(|(_, margin)| *margin >= INSIDE))
            .map(|(uv, _)| point(sides, end_p, uv))
            .or_else(|| boundary(c, sides, last_t, t_end, hints(&last_q)));

        let mut done: Vec<CurvePoint> = Vec::with_capacity(mid_pts.len() + 2);
        if let Some(q) = start_pt {
            done.push(q);
        }
        done.extend(mid_pts.into_iter().map(|(_, q)| q));
        if let Some(q) = end_pt {
            done.push(q);
        }
        if done.len() > 1 {
            orient(sides, &mut done);
            out.arcs.push(Arc {
                kind: CurveKind::Crossing,
                points: done,
            });
        }
    }
}

/// The point where the ellipse leaves the domains between parameter `inside`
/// and parameter `outside`, on the inside.
fn boundary(
    c: &Ellipse,
    sides: &[Side; 2],
    mut inside: f64,
    mut outside: f64,
    hint: [Option<(f64, f64)>; 2],
) -> Option<CurvePoint> {
    let probe = |t: f64| {
        let p = c.at(t);
        place(sides, p, hint)
            .filter(|(_, m)| *m >= INSIDE)
            .or_else(|| place(sides, p, [None, None]))
    };
    for _ in 0..60 {
        let mid = 0.5 * (inside + outside);
        if probe(mid).is_some_and(|(_, m)| m >= INSIDE) {
            inside = mid;
        } else {
            outside = mid;
        }
    }
    let p = c.at(inside);
    let (uv, _) = probe(inside)?;
    Some(point(sides, p, uv))
}

/// Points reversed where they run against nA × nB, summed along them.
fn orient(sides: &[Side; 2], points: &mut [CurvePoint]) {
    let [side_a, side_b] = sides;
    let along: f64 = points
        .windows(2)
        .map(|w| match w {
            [x, y] => {
                let (na, nb) = (side_a.at(x.a.u, x.a.v).1, side_b.at(x.b.u, x.b.v).1);
                dot(cross(na, nb), sub(y.p, x.p))
            }
            _ => 0.0,
        })
        .sum();
    if along < 0.0 {
        points.reverse();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::patches::geom3::{Frame, V3 as Exact3};

    /// Doot Round 7a #4: unit circle clipped against `x >= 1 - 2^-50` must NOT
    /// swallow the two real roots (`disc = 2^-49 - 2^-100`) into a single
    /// tangency angle `t = 0`; it must emit both roots enclosing the `8.43e-8 rad` arc.
    #[test]
    fn doot_r7_discriminant_band_unit_circle_keeps_micro_arc() {
        let c = Ellipse {
            center: [0.0, 0.0, 0.0],
            e1: [1.0, 0.0, 0.0],
            e2: [0.0, 1.0, 0.0],
            r1: 1.0,
            r2: 1.0,
        };
        let x_cut = 1.0 - det::powi(2.0, -50);
        let mut events = Vec::new();
        ellipse_plane_events(&c, [x_cut, 0.0, 0.0], [1.0, 0.0, 0.0], &mut events);
        events.sort_by(f64::total_cmp);
        let expected = det::acos(x_cut);
        assert!(
            events.iter().any(|&t| (t - expected).abs() < 1e-12),
            "missing +delta ({expected}) in {events:?}"
        );
        assert!(
            events.iter().any(|&t| (t - (TAU - expected)).abs() < 1e-12),
            "missing -delta ({}) in {events:?}",
            TAU - expected
        );

        // Full `quadric::clip` against a plane `[x_cut, 2] x [-2, 2]` and unit sphere.
        let plane = Patch {
            u_degree: 1,
            v_degree: 1,
            u_count: 2,
            v_count: 2,
            poles: vec![
                [x_cut, -2.0, 0.0],
                [x_cut, 2.0, 0.0],
                [2.0, -2.0, 0.0],
                [2.0, 2.0, 0.0],
            ],
            weights: None,
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: Some(Surf::Plane {
                f: Frame {
                    o: Exact3::new(0.0, 0.0, 0.0),
                    z: Exact3::new(0.0, 0.0, 1.0),
                    x: Exact3::new(1.0, 0.0, 0.0),
                },
            }),
        };
        let sphere = crate::patches::shapes::sphere(
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            1.0,
            [0.0, 360.0],
            [-90.0, 90.0],
        );
        let sides = [
            Side::with_pieces(&plane, 0, plane.bezier_pieces(0).unwrap()).unwrap(),
            Side::with_pieces(&sphere, 0, sphere.bezier_pieces(0).unwrap()).unwrap(),
        ];
        // Also verify Doot Round 7a #3: an outside query (-1e-11) on `plane` stays strictly outside.
        let out_uv = sides[0]
            .place([x_cut - 1e-11, 0.0, 0.0], None)
            .expect("invert near plane edge");
        assert!(
            sides[0].margin(out_uv, 0.0) < 0.0,
            "outside query (-1e-11) turned inside: {out_uv:?}"
        );

        let mut closed = Closed::default();
        let settings = Settings {
            contact: 1e-11,
            max_step: 0.02,
            max_turn: 0.06,
        };
        clip(&c, &sides, &settings, &mut closed);
        assert_eq!(
            closed.arcs.len(),
            1,
            "unit circle with x >= 1 - 2^-50 must preserve 1 micro-arc, got {}",
            closed.arcs.len()
        );
        let pts = &closed.arcs[0].points;
        let span_y = (pts.last().unwrap().p[1] - pts.first().unwrap().p[1]).abs();
        assert!(
            (span_y - 2.0 * expected).abs() < 1e-9,
            "micro-arc y-span {span_y} != expected {}",
            2.0 * expected
        );
    }
}
