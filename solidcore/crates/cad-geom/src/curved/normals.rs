//! Pairs of surfaces of revolution whose axes are neither shared nor parallel, in closed form or
//! along one circle: every pair of points where the distance between two whole surfaces is
//! stationary. However near parallel the axes are, the pairs are as good as the surfaces are given:
//! what rounding does to them is what moving a surface by a rounding of its size does, and the least
//! distance between two faces changes by no more than either moves.
use std::f64::consts::TAU;

use cad_values::Vec3;

use crate::det::DetMath;
use crate::prelude::*;

use super::geom::{Curve, Fun, Kind, Range, Surf, profile};
use super::special::{Near, square_to, unit};

/// A cylinder or a cone as lines turned about an axis: the sine and cosine of the half-angle (0 and 1
/// for a cylinder) and the radius at the frame's origin.
#[derive(Clone, Copy)]
pub(crate) struct Ruled {
    pub o: Vec3,
    pub a: Vec3,
    pub sn: f64,
    pub cs: f64,
    pub r: f64,
}

pub(crate) fn ruled(s: &Surf) -> Option<Ruled> {
    let (sn, cs, r) = match s.kind {
        Kind::Cylinder { r } => (0.0, 1.0, r),
        Kind::Cone { half } => {
            let (sn, cs) = half.det_sin_cos();
            (sn, cs, 0.0)
        }
        _ => return None,
    };
    let (o, a) = (s.f.o, s.f.a);
    Some(Ruled { o, a, sn, cs, r })
}

impl Ruled {
    /// The line of the surface whose normal away from the axis is `n`: a point of it and its direction.
    fn line(&self, n: Vec3) -> (Vec3, Vec3) {
        let e = (n + self.a * self.sn) * (1.0 / self.cs);
        (self.o + e * self.r, e * self.sn + self.a * self.cs)
    }
}

/// Two cylinders or cones, not both cylinders, whose axes are not within `near.turn` of parallel
/// (`None` where they are): the pairs of interior points where the distance is stationary.
///
/// The line through such a pair is square to both surfaces, along one direction `n`. A cone's normal
/// makes one angle with its axis all over it, so `n` has a given height along each of the two axes:
/// at most two directions have, for each way round of the second normal. Each names one line on each
/// surface, both square to `n`, and the pair is where those lines are nearest. Lines within
/// `near.turn` of parallel are left out: turning one surface about `n` by that makes them parallel,
/// and their nearest points a line of pairs, which ends where a face does.
pub(crate) fn common_normals(sa: &Surf, sb: &Surf, near: Near) -> Option<Vec<(Vec3, Vec3)>> {
    let (p, q) = (ruled(sa)?, ruled(sb)?);
    // The second axis turned to run with the first, as cos · a + sin · b.
    let way = if p.a.dot(q.a) < 0.0 { -1.0 } else { 1.0 };
    let across = square_to(q.a * way, p.a);
    let sin = across.len();
    if sin <= near.turn || p.cs <= 0.0 || q.cs <= 0.0 {
        return None;
    }
    let b = across * (1.0 / sin);
    let c = p.a.cross(b);
    // 1 - cos, without the loss of taking it so.
    let short = sin * sin / (1.0 + (1.0 - sin * sin).max(0.0).sqrt());
    let w = q.o - p.o;
    let mut out = Vec::new();
    // `n` is the first surface's normal away from its axis, `side * n` the second's.
    for side in [1.0, -1.0] {
        let height = -way * side * q.sn;
        // n = -sin₁ a + along b ± rest c, with n · (cos a + sin b) = height. For two cones of one angle
        // `sin₁ + height` is 0 exactly, and what is left is small in the angle between the axes.
        let along = ((p.sn + height) - short * p.sn) / sin;
        let rest = p.cs * p.cs - along * along;
        if rest < 0.0 {
            continue;
        }
        for k in [1.0, -1.0] {
            let n = b * along + c * (k * rest.sqrt()) - p.a * p.sn;
            let ((p0, d1), (q0, d2)) = (p.line(n), q.line(n * side));
            let m = n.cross(d1);
            let turned = d2.dot(m);
            if turned.abs() <= near.turn {
                continue;
            }
            let w = w + (q0 - q.o) - (p0 - p.o);
            let t2 = -w.dot(m) / turned;
            let t1 = w.dot(d1) + t2 * d2.dot(d1);
            // A cone ends at its apex, which is one of the part's points.
            if (p.sn > 0.0 && t1 < 0.0) || (q.sn > 0.0 && t2 < 0.0) {
                continue;
            }
            out.push((p0 + d1 * t1, q0 + d2 * t2));
        }
    }
    Some(out)
}

/// Most pieces of a circle [`halved`] looks at. Plain zeros take some hundreds. Where the function is
/// all but flat to the third order about a zero, or comes within about 1e-8 of 0 and turns back, it can
/// keep up to millions on the way: past these its zeros are not told, those elsewhere included.
const MAX_PIECES: usize = 32_768;

/// Where a function round a circle is 0, for one whose derivative is never more than `bound`: `[0, 2π)`
/// is cut into `n` pieces and those are halved, dropping every piece whose ends' values add to more
/// than its width times `bound`, and `slack` for their rounding (it holds none), down to pieces of
/// `least`. `None` where more pieces are left than a few zeros leave, or none is, or they take more than
/// [`MAX_PIECES`] to find.
pub(crate) fn halved(
    g: impl Fn(f64) -> f64,
    bound: f64,
    slack: f64,
    n: usize,
    least: f64,
) -> Option<Vec<f64>> {
    let at = |k: usize| TAU * k as f64 / n as f64;
    let mut stack: Vec<(f64, f64, f64, f64)> = (0..n)
        .map(|k| (at(k), at(k + 1), g(at(k)), g(at(k + 1))))
        .collect();
    let mut zeros = Vec::new();
    let mut looked = 0usize;
    while let Some((lo, hi, glo, ghi)) = stack.pop() {
        looked += 1;
        if looked > MAX_PIECES {
            return None;
        }
        if glo.abs() + ghi.abs() > bound * (hi - lo) + slack {
            continue;
        }
        let mid = 0.5 * (lo + hi);
        if hi - lo <= least {
            zeros.push(mid);
            if zeros.len() > 256 {
                return None;
            }
            continue;
        }
        let gm = g(mid);
        stack.push((lo, mid, glo, gm));
        stack.push((mid, hi, gm, ghi));
    }
    (!zeros.is_empty()).then_some(zeros)
}

/// [`halved`] for a function that has a zero, down to pieces of 1e-11 rad.
fn zeros_round(g: impl Fn(f64) -> f64, bound: f64) -> Option<Vec<f64>> {
    if !bound.is_finite() {
        return None;
    }
    if bound <= 0.0 {
        // The same all round: any point is one.
        return Some(vec![0.0]);
    }
    // Rounding of `g`, whose terms are under `bound`, its angle off by an ulp of 2π.
    halved(g, bound, 1e-14 * bound, 32, 1e-11)
}

/// The height along the other surface's axis and the squared distance from it, round a circle, with
/// what they and their derivatives reach.
struct Round {
    z: Fun,
    q: Fun,
    zr: Range,
    qr: Range,
}

/// A torus and a cone, or two tori, whose axes are neither shared nor parallel: the pairs of points
/// where the distance is stationary; `None` where they are not found (the faces are then searched).
///
/// A line square to a torus goes through its core circle, square to it, so the pairs lie on the lines
/// from the core circle square to the other surface whose length is stationary along the circle. With
/// `q` the squared distance from the other axis and `z` the height along it, the length to a cone is
/// `±cos √q - sin z`, and to another core circle of radius `b` the root of `(±√q - b)² + z²`.
/// The derivative of either, times `√q` (above 0: a circle that comes to the axis is not taken), is
/// bracketed to its zeros with a bound on its own derivative; every term of both is small as the angle
/// between the axes and their distance are, so they are as many however small those are.
pub(crate) fn round_core(torus: &Surf, other: &Surf) -> Option<Vec<(Vec3, Vec3)>> {
    let Kind::Torus { big, small } = torus.kind else {
        return None;
    };
    let core = Curve::Arc {
        f: torus.f,
        r: big,
        span: TAU,
    };
    let prof = profile(&core, other);
    let round = Round {
        z: prof.z,
        q: prof.q,
        zr: prof.z.range(0.0, TAU),
        qr: prof.q.range(0.0, TAU),
    };
    if round.qr.lo <= 0.0 {
        return None;
    }
    match other.kind {
        Kind::Cone { half } => core_to_cone(torus, small, other, half, &round),
        Kind::Torus { big: b, small: s } => core_to_core(torus, small, other, (b, s), &round),
        _ => None,
    }
}

fn core_to_cone(
    torus: &Surf,
    small: f64,
    cone: &Surf,
    half: f64,
    Round { z, q, zr, qr }: &Round,
) -> Option<Vec<(Vec3, Vec3)>> {
    let Kind::Torus { big, .. } = torus.kind else {
        return None;
    };
    let (sn, cs) = half.det_sin_cos();
    let (rlo, rhi) = (qr.lo.sqrt(), qr.hi.sqrt());
    let bound = cs * qr.d2 + 2.0 * sn * (zr.d2 * rhi + zr.d1 * qr.d1 / (2.0 * rlo));
    let mut out = Vec::new();
    for k in [1.0, -1.0] {
        let slope = |u: f64| {
            let ((_, z1), (qv, q1)) = (z.at(u), q.at(u));
            k * cs * q1 - 2.0 * sn * z1 * qv.max(0.0).sqrt()
        };
        for u in zeros_round(slope, bound)? {
            let x = torus.f.o + torus.f.radial(u) * big;
            let e = cone.f.cyl(x).2?;
            let line = e * (k * sn) + cone.f.a * cs;
            let t = (x - cone.f.o).dot(line);
            if t <= 0.0 {
                continue;
            }
            let n = e * (k * cs) - cone.f.a * sn;
            out.extend([1.0, -1.0].map(|j| (x + n * (j * small), cone.f.o + line * t)));
        }
    }
    Some(out)
}

fn core_to_core(
    torus: &Surf,
    small: f64,
    other: &Surf,
    (b, s): (f64, f64),
    Round { z, q, zr, qr }: &Round,
) -> Option<Vec<(Vec3, Vec3)>> {
    let Kind::Torus { big, .. } = torus.kind else {
        return None;
    };
    let (rlo, rhi) = (qr.lo.sqrt(), qr.hi.sqrt());
    let zmax = zr.lo.abs().max(zr.hi.abs());
    // The slope is q' (√q ∓ b) + 2 √q z z'; its derivative, but for the first factor's part:
    let rest = qr.d1 * qr.d1 / (2.0 * rlo)
        + 2.0 * rhi * (zr.d1 * zr.d1 + zmax * zr.d2)
        + zmax * zr.d1 * qr.d1 / rlo;
    let mut out = Vec::new();
    for k in [1.0, -1.0] {
        let slope = |u: f64| {
            let ((zv, z1), (qv, q1)) = (z.at(u), q.at(u));
            let root = qv.max(0.0).sqrt();
            q1 * (root - k * b) + 2.0 * root * zv * z1
        };
        let bound = qr.d2 * (rlo - k * b).abs().max((rhi - k * b).abs()) + rest;
        for u in zeros_round(slope, bound)? {
            let x = torus.f.o + torus.f.radial(u) * big;
            let e = other.f.cyl(x).2?;
            let y = other.f.o + e * (k * b);
            let n = unit(y - x).unwrap_or(e);
            for i in [1.0, -1.0] {
                for j in [1.0, -1.0] {
                    out.push((x + n * (i * small), y + n * (j * s)));
                }
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::super::apart::apart;
    use super::super::geom::Frame;
    use super::*;

    /// Numbers in 0..1, the same ones each run.
    struct Draw(u64);
    impl Draw {
        fn next(&mut self) -> f64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
        fn within(&mut self, lo: f64, hi: f64) -> f64 {
            lo + (hi - lo) * self.next()
        }
    }

    /// A surface with its axis turned by `tilt` from z some way round and its origin up to `off` from
    /// the z axis, and the range of its second parameter.
    fn surface(d: &mut Draw, kind: usize, tilt: f64, off: f64) -> (Surf, [f64; 2]) {
        let (way, at) = (d.within(0.0, TAU), d.within(0.0, TAU));
        let up = if d.next() < 0.5 { 1.0 } else { -1.0 };
        let a = Vec3::new(
            way.det_cos() * tilt.det_sin(),
            way.det_sin() * tilt.det_sin(),
            tilt.det_cos(),
        );
        let o = Vec3::new(at.det_cos(), at.det_sin(), 0.0) * d.within(0.0, off)
            + Vec3::Z * d.within(-6.0, 6.0);
        let (kind, levels) = match kind {
            0 => (
                Kind::Cylinder {
                    r: d.within(1.0, 8.0),
                },
                [-5.0, d.within(-4.0, 9.0)],
            ),
            1 => (
                Kind::Cone {
                    half: d.within(0.05, 1.3),
                },
                [d.within(0.0, 3.0), d.within(4.0, 12.0)],
            ),
            _ => (
                Kind::Torus {
                    big: d.within(4.0, 9.0),
                    small: d.within(0.2, 3.0),
                },
                [0.0, TAU],
            ),
        };
        let f = Frame::new(o, a * up).unwrap();
        (
            Surf {
                kind,
                f,
                sense: if d.next() < 0.5 { 1.0 } else { -1.0 },
            },
            levels,
        )
    }

    const KINDS: [(usize, usize); 5] = [(1, 1), (0, 1), (1, 0), (2, 1), (2, 2)];
    const TILTS: [f64; 9] = [1e-10, 1e-9, 1e-7, 1e-6, 1e-5, 1e-4, 1e-2, 0.3, 1.2];

    fn pairs_of(sa: &Surf, sb: &Surf) -> Option<Vec<(Vec3, Vec3)>> {
        common_normals(sa, sb, Near::new(20.0)).or_else(|| round_core(sa, sb))
    }

    /// A function flat to the third order about a zero is not halved for ever there: after so many
    /// pieces its zeros are given up. One with plain zeros has all of them.
    #[test]
    fn zeros_round_a_circle_take_a_bounded_number_of_pieces() {
        let calls = std::cell::Cell::new(0usize);
        let zeros = |off: f64| {
            calls.set(0);
            let g = |u: f64| {
                calls.set(calls.get() + 1);
                u.det_sin() - 0.5 * (2.0 * u).det_sin() + off * u.det_cos()
            };
            zeros_round(g, 2.0 + off)
        };
        for off in [0.0, 1e-12, 1e-9, 1e-6] {
            assert!(zeros(off).is_none(), "{off:e}");
            assert!(calls.get() <= MAX_PIECES, "{off:e}: {}", calls.get());
        }
        let found = zeros(0.1).unwrap();
        assert!(calls.get() < 1000, "{}", calls.get());
        // One zero each side of pi, and nothing else.
        let g = |u: f64| u.det_sin() - 0.5 * (2.0 * u).det_sin() + 0.1 * u.det_cos();
        for (lo, hi) in [(3.0, 3.2), (5.6, 5.8)] {
            assert!(g(lo) * g(hi) < 0.0);
            assert!(found.iter().any(|u| (lo..hi).contains(u)), "{found:?}");
        }
        assert!(found.iter().all(|u| g(*u).abs() < 1e-10), "{found:?}");
        // Zeros at 1 and past pi, and one all but there at 0.
        let nearly = |off: f64| {
            calls.set(0);
            let g = |u: f64| {
                calls.set(calls.get() + 1);
                (1.0 - u.det_cos() + off) * (u - 1.0).det_sin()
            };
            zeros_round(g, 3.0 + off)
        };
        let found = nearly(1e-4).unwrap();
        for at in [1.0, 1.0 + std::f64::consts::PI] {
            assert!(found.iter().any(|u| (u - at).abs() < 1e-10), "{found:?}");
        }
        assert!(nearly(1e-12).is_none() && calls.get() <= MAX_PIECES);
    }

    /// Every pair found is stationary: on both surfaces, the line between its points square to both.
    /// And every place where going to the nearest point of one surface and back to the other's ends,
    /// apart from an apex, is one of the pairs (to the distance: near parallel they lie in a row).
    #[test]
    fn stationary_pairs_are_all_found() {
        let mut d = Draw(11);
        let (mut ended, mut none) = (0, 0);
        for i in 0..3000 {
            let (ka, kb) = KINDS[i % KINDS.len()];
            let tilt = TILTS[(i / KINDS.len()) % TILTS.len()];
            let off = [1e-7, 0.5, 20.0][i % 3];
            let ((sa, la), (sb, _)) = (
                surface(&mut d, ka, tilt, off),
                surface(&mut d, kb, 0.0, 0.0),
            );
            let Some(pairs) = pairs_of(&sa, &sb) else {
                none += 1;
                continue;
            };
            for (p, q) in &pairs {
                let size = 1.0 + (*p - sa.f.o).len() + (*q - sb.f.o).len();
                assert!(
                    sa.near(*p).g.abs() < 1e-13 * size && sb.near(*q).g.abs() < 1e-13 * size,
                    "{i}: off"
                );
                let (Some(n1), Some(n2)) = (sa.near(*p).n, sb.near(*q).n) else {
                    continue;
                };
                // Nearer an apex than its place is known there is no normal to compare.
                let at_apex =
                    |s: &Surf, x: Vec3| matches!(s.kind, Kind::Cone { .. }) && x.dist(s.f.o) < 1e-6;
                if at_apex(&sa, *p) || at_apex(&sb, *q) {
                    continue;
                }
                let w = *q - *p;
                // Along the lines of nearly parallel surfaces the place is only as good as rounding over
                // the angle, which the distance does not feel.
                assert!(
                    w.cross(n1).len() < 1e-7 * size && w.cross(n2).len() < 1e-7 * size,
                    "{i}: {sa:?} {sb:?} {p:?} {q:?}"
                );
            }
            for _ in 0..8 {
                let mut p = sa.point(d.within(0.0, TAU), d.within(la[0], la[1]));
                let mut last = f64::INFINITY;
                for _ in 0..4000 {
                    let Some(q) = sb.near(p).foot else { break };
                    let Some(back) = sa.near(q).foot else { break };
                    let gap = back.dist(q);
                    p = back;
                    if last - gap < 1e-15 {
                        break;
                    }
                    last = gap;
                }
                let Some(q) = sb.near(p).foot else { continue };
                let gap = p.dist(q);
                let square = match (sa.near(p).n, sb.near(q).n) {
                    (Some(n1), Some(n2)) => (q - p).cross(n1).len().max((q - p).cross(n2).len()),
                    _ => f64::INFINITY,
                };
                let apex =
                    |s: &Surf, x: Vec3| matches!(s.kind, Kind::Cone { .. }) && x.dist(s.f.o) < 1e-3;
                if gap < 1e-3
                    || square > 1e-6
                    || apex(&sa, p)
                    || apex(&sb, q)
                    || (p - sa.f.o).len() > 100.0
                {
                    continue;
                }
                // Lines nearly parallel are still walked along after this many steps.
                let miss = pairs
                    .iter()
                    .map(|(a, b)| (a.dist(*b) - gap).abs())
                    .fold(f64::INFINITY, f64::min);
                if tilt >= 1e-2 {
                    ended += 1;
                    assert!(miss < 1e-6, "{i}: {sa:?} {sb:?} at {gap} by {miss}");
                }
            }
        }
        assert!(ended > 200 && none < 200, "{ended} {none}");
    }

    /// Faces told not to meet do not: all over the first the second's surface is on one side, and
    /// further than nothing. And those with nearly one axis, one inside the other, are told.
    #[test]
    fn faces_told_apart_are() {
        let mut d = Draw(5);
        let (mut told, mut clear) = (0, 0);
        for i in 0..6000 {
            let (ka, kb) = [
                (0, 0),
                (1, 1),
                (0, 1),
                (1, 0),
                (2, 1),
                (2, 2),
                (2, 0),
                (0, 2),
            ][i % 8];
            let (tilt, off) = (TILTS[(i / 8) % TILTS.len()], [1e-7, 0.5, 20.0][i % 3]);
            let ((sa, la), (sb, lb)) = (
                surface(&mut d, ka, tilt, off),
                surface(&mut d, kb, 0.0, 0.0),
            );
            if la[1] <= la[0] || lb[1] <= lb[0] {
                continue;
            }
            // How near the first face comes to the second, and whether it is on both sides of it.
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for u in 0..48 {
                for v in 0..=24 {
                    let p = sa.point(
                        TAU * f64::from(u) / 48.0,
                        la[0] + (la[1] - la[0]) * f64::from(v) / 24.0,
                    );
                    let nr = sb.near(p);
                    let on = nr.foot.is_none_or(|q| {
                        let at = sb.param(q)[1];
                        at >= lb[0] - 1e-9 && at <= lb[1] + 1e-9
                    });
                    if on {
                        (lo, hi) = (lo.min(nr.g), hi.max(nr.g));
                    }
                }
            }
            if apart(&sa, la, &sb, lb) {
                told += 1;
                // On one side as far as the second face goes: a change of side between two samples is
                // a meeting, unless it is past the face's end between them.
                assert!(
                    lo > 0.0 || hi < 0.0 || lo == f64::INFINITY || (kb < 2 && off > 1.0),
                    "{i}: {sa:?} {la:?} {sb:?} {lb:?} {lo} {hi}"
                );
            } else if lo > 0.0 || hi < 0.0 {
                clear += 1;
            }
        }
        assert!(told > 1000, "{told} told, {clear} clear and not told");
    }

    /// A plug in a seat of the same taper, their axes at any small angle: told apart down to a gap of
    /// a few times what the turn moves it, and never once it is through.
    #[test]
    fn a_plug_in_its_seat_is_told_apart() {
        for half in [0.2f64.det_atan(), 0.25 * std::f64::consts::PI, 1.2] {
            for tilt in [0.0, 1e-12, 1e-9, 1e-7, 1e-6, 1e-5, 1e-4, 1e-3] {
                for gap in [1e-6, 1e-4, 1e-2] {
                    let a = Vec3::new(tilt.det_sin(), 0.0, tilt.det_cos());
                    let cone = |o: Vec3, a: Vec3| Surf {
                        kind: Kind::Cone { half },
                        f: Frame::new(o, a).unwrap(),
                        sense: 1.0,
                    };
                    let seat = cone(Vec3::ZERO, Vec3::Z);
                    // Turned about its apex, `gap` in from the seat's wall.
                    let plug = |gap: f64| cone(Vec3::Z * (gap / half.det_sin()), a);
                    let levels = [2.0, 12.0];
                    // The wall comes nearer by the angle times the distance from the apex.
                    // (and by its square, less).
                    let near = gap + 12.0 * tilt + 40.0 * tilt * tilt;
                    let far = 12.0 * tilt - gap;
                    assert!(
                        apart(&plug(near + 1e-9), levels, &seat, [1.0, 14.0]),
                        "{half} {tilt} {gap}"
                    );
                    if tilt > 0.0 && far > 0.0 {
                        assert!(
                            !apart(&plug(far * 0.99), levels, &seat, [1.0, 14.0]),
                            "{half} {tilt} {gap}"
                        );
                    }
                }
            }
        }
    }
}
