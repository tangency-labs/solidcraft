//! Which way two or three surfaces cross at an edge or a corner before a move, so that the
//! reach is taken to the meeting that crosses the same way after it.
//!
//! Not upstream (solidcraft#39008). As surfaces move, their meeting moves with them, and the
//! sign of `(grad a x grad b) . t` along an edge of direction `t`, or of the determinant of the
//! three gradients at a corner, changes only where the surfaces become tangent, where the
//! meeting ends. A line that crosses a closed surface comes out of it again, the other way: once
//! a round top has moved up past its own axis, that second meeting is the nearer one, and an
//! extension that reaches only it is too short for the edge. All of this is plain arithmetic
//! that chooses a root; the root's distance is proved as before ([`super::trace_quadric_piece`],
//! [`super::quadric::meet`]). Where nothing is told, the nearest meeting is taken. No recursion.

use super::quadric::{value_and_normal, Radical};
use super::{edge_nurbs, point_and_tangent, Implicit, Ivl, Tangent};
use crate::error::Result;
use crate::geom::vector3d::{sqrt, Vec3};
use crate::topology::{edge, Brep, EdgeId};

/// Where along an edge the crossing is read: it is told only where it is the same at each.
const READ_AT: [f64; 3] = [0.5, 0.25, 0.75];

/// Into how many steps the line is cut across a torus's extent to find where it crosses it.
const TORUS_STEPS: u32 = 256;

/// The plane of `t` as an implicit surface, its gradient the plane's stored normal.
pub(super) fn plane_of(t: &Tangent) -> Implicit {
    Implicit::Plane {
        origin: t.point,
        normal: t.raw,
    }
}

/// The plane `old` with its normal turned to the side the moved plane `new`'s is on.
pub(super) fn turned_as(old: Implicit, new: &Tangent) -> Implicit {
    match old {
        Implicit::Plane { origin, normal } if normal.dot(new.raw) < 0.0 => Implicit::Plane {
            origin,
            normal: -normal,
        },
        same => same,
    }
}

/// The sign of `(a x b) . c`, `None` within `sine` of zero for the unit vectors, or for one
/// without a direction.
pub(super) fn turn(a: Vec3, b: Vec3, c: Vec3, sine: f64) -> Option<bool> {
    let volume = a.unitize().ok()?.cross(b.unitize().ok()?);
    let volume = volume.dot(c.unitize().ok()?);
    (volume.abs() > sine).then_some(volume > 0.0)
}

/// [`turn`] of the gradients of three surfaces at `p`.
pub(super) fn corner_turn(p: Vec3, three: [Option<Implicit>; 3], sine: f64) -> Option<bool> {
    let [a, b, c] = three;
    let normal = |q: Option<Implicit>| value_and_normal(&q?, p).map(|(_, n)| n);
    turn(normal(a)?, normal(b)?, normal(c)?, sine)
}

/// What `read` tells at the edge's points and tangents ([`READ_AT`]), where it is one answer.
fn along_edge(
    b: &Brep,
    e: EdgeId,
    read: &dyn Fn(Vec3, Vec3) -> Option<bool>,
) -> Result<Option<bool>> {
    let Some(cn) = edge_nurbs(b, e)? else {
        return Ok(None);
    };
    let interval = edge::interval(b, e)?;
    let mut told = None;
    for at in READ_AT {
        let Some((p, t)) = point_and_tangent(&cn, Ivl::from(interval.evaluate(at)))? else {
            return Ok(None);
        };
        let middle = |d: super::Dv| Vec3::new(d.x.v.mid(), d.y.v.mid(), d.z.v.mid());
        let here = read(middle(p), middle(t));
        if here.is_none() || told.is_some_and(|told| Some(told) != here) {
            return Ok(None);
        }
        told = here;
    }
    Ok(told)
}

/// The sign of `(grad a x grad b) . t` along the edge `e` of the surfaces `was`.
pub(super) fn edge_turn(
    b: &Brep,
    e: EdgeId,
    was: [Implicit; 2],
    sine: f64,
) -> Result<Option<bool>> {
    along_edge(b, e, &|p, t| {
        let [(_, first), (_, second)] =
            [value_and_normal(&was[0], p)?, value_and_normal(&was[1], p)?];
        turn(first, second, t, sine)
    })
}

/// The one radical plane of the surfaces `was`, where they have one.
fn one_radical(was: [Implicit; 2]) -> Option<Radical> {
    match Radical::planes(&was[0], &was[1], true)?.as_slice() {
        [one] => Some(*one),
        _ => None,
    }
}

/// Whether the quadric that carries the radical plane of `was` rises along the plane's trace
/// across the edge `e` ([`super::Trace::rises`]).
pub(super) fn radical_rises(
    b: &Brep,
    e: EdgeId,
    was: [Implicit; 2],
    sine: f64,
) -> Result<Option<bool>> {
    let Some(radical) = one_radical(was) else {
        return Ok(None);
    };
    along_edge(b, e, &|p, t| {
        let (_, up) = value_and_normal(radical.quadric(), p)?;
        turn(up, radical.normal(), t, sine)
    })
}

/// [`radical_rises`] along the line where the plane of normal `plane` meets the radical plane,
/// at the corner `p`.
pub(super) fn radical_rises_at(
    p: Vec3,
    plane: Vec3,
    was: [Option<Implicit>; 2],
    sine: f64,
) -> Option<bool> {
    let [Some(a), Some(b)] = was else {
        return None;
    };
    let radical = one_radical([a, b])?;
    let (_, up) = value_and_normal(radical.quadric(), p)?;
    turn(up, plane, radical.normal(), sine)
}

/// How two surfaces cross at a meeting before a move, and which of them stay.
#[derive(Debug, Clone, Copy)]
pub(super) struct Sense {
    /// The sign of `(grad a x grad b) . n`, `n` the normal of the section they are met in.
    pub turn: bool,
    /// Whether `a`, and whether `b`, stays where it is.
    pub stays: [bool; 2],
}

/// The displacement from `p` of the crossing of `a`, `b` and the plane `normal . d = height`
/// nearest `p` along the surface that holds `p` (the one that stays, else the nearer of the
/// two: where the moved surface's other crossing comes to lie on `p`, both hold it, and only
/// the one that stays leads to the corner moved), of those where
/// `(grad a x grad b) . normal` has the sign of `sense`: taken on that surface's tangent line in
/// the plane, exact where the surface is ruled along it, a start for Newton's method elsewhere.
pub(super) fn crossing_near(
    p: Vec3,
    (normal, height): (Vec3, f64),
    [a, b]: [&Implicit; 2],
    sense: Sense,
) -> Option<[f64; 3]> {
    let square = normal.length_squared();
    let base = p + normal * (height / square);
    let ((fa, ga), (fb, gb)) = (value_and_normal(a, base)?, value_and_normal(b, base)?);
    // the distances to first order
    let near = |f: f64, g: Vec3| f.abs() / g.length();
    let first = match sense.stays {
        [true, false] => true,
        [false, true] => false,
        _ => near(fa, ga) <= near(fb, gb),
    };
    let (kept, other) = if first { (ga, b) } else { (gb, a) };
    let along = normal.cross(kept).unitize().ok()?;
    let value = |s: f64| value_and_normal(other, base + along * s).map(|(f, _)| f);
    let mut best: Option<f64> = None;
    for s in line_roots(other, base, &value)? {
        let x = base + along * s;
        let ((_, ga), (_, gb)) = (value_and_normal(a, x)?, value_and_normal(b, x)?);
        if turn(ga, gb, normal, 0.0) == Some(sense.turn) && best.is_none_or(|b| s.abs() < b.abs()) {
            best = Some(s);
        }
    }
    let found = base + along * best? - p;
    let found = [found.x, found.y, found.z];
    found.iter().all(|x| x.is_finite()).then_some(found)
}

/// The parameters at which a line from `base`, on which `q`'s function is `value`, crosses `q`:
/// a plane's one and a cone's or a sphere's two in closed form, a torus's by halving each step
/// ([`TORUS_STEPS`]) over which the sign changes.
fn line_roots(q: &Implicit, base: Vec3, value: &dyn Fn(f64) -> Option<f64>) -> Option<Vec<f64>> {
    let quadratic = |scale: f64| -> Option<Vec<f64>> {
        let scale = if scale > 0.0 { scale } else { 1.0 };
        let (before, here, after) = (value(-scale)?, value(0.0)?, value(scale)?);
        // here + b s + a s², s in units of `scale`
        let (a, b) = (0.5 * (after + before) - here, 0.5 * (after - before));
        let square = b * b - 4.0 * a * here;
        if square.is_nan() || square <= 0.0 {
            return Some(Vec::new());
        }
        let w = -0.5 * (b + sqrt(square).copysign(b));
        let roots = [w / a, here / w];
        Some(
            roots
                .iter()
                .filter(|s| s.is_finite())
                .map(|s| s * scale)
                .collect(),
        )
    };
    match *q {
        Implicit::Plane { .. } => {
            let (here, after) = (value(0.0)?, value(1.0)?);
            let s = here / (here - after);
            Some(if s.is_finite() { vec![s] } else { Vec::new() })
        }
        Implicit::Cone { radius, .. } | Implicit::Sphere { radius, .. } => quadratic(radius.abs()),
        Implicit::Torus {
            centre,
            major,
            minor,
            ..
        } => {
            let far = (base - centre).length() + major.abs() + minor.abs();
            let at = |i: u32| far * (2.0 * f64::from(i) / f64::from(TORUS_STEPS) - 1.0);
            let mut roots = Vec::new();
            let mut before = value(at(0))?;
            for i in 1..=TORUS_STEPS {
                let after = value(at(i))?;
                if (before < 0.0) != (after < 0.0) {
                    let (mut lo, mut hi) = (at(i - 1), at(i));
                    // (each halving gains a bit: down to a 2^-40 of the step)
                    for _ in 0..40 {
                        let middle = 0.5 * (lo + hi);
                        if (value(middle)? < 0.0) == (before < 0.0) {
                            lo = middle;
                        } else {
                            hi = middle;
                        }
                    }
                    roots.push(0.5 * (lo + hi));
                }
                before = after;
            }
            Some(roots)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::Kernel;
    use crate::offset::offset_executive::reach::quadric::{meet, Section};

    /// The wall of solidcraft#39008: its side `x = 8`, whose line crosses the cylinder of radius
    /// 9 about z that has moved up `up`, from the old corner at height `c = sqrt(17)`. Up `up`
    /// the crossings lie `up` above it and `2 c - up` below it; which is taken is told by the
    /// sense alone, before and past the height at which the lower one is nearer.
    #[test]
    fn the_crossing_of_the_same_sense_is_taken_however_far() {
        let c = 17f64.sqrt();
        let p = Vec3::new(8.0, c, 0.0);
        let side = Implicit::Plane {
            origin: p,
            normal: Vec3::X,
        };
        let round = |y: f64| Implicit::Cone {
            origin: Vec3::new(0.0, y, 0.0),
            axis: Vec3::Z,
            radius: 9.0,
            tan_angle: 0.0,
        };
        let sense = corner_turn(p, [Some(side), Some(round(0.0)), Some(plane_z())], 1e-3).unwrap();
        for up in [0.5, 0.9 * c, 1.1 * c, 2.0 * c, 5.0 * c] {
            let near = |turn| {
                let sense = Sense {
                    turn,
                    stays: [true, false],
                };
                crossing_near(p, (Vec3::Z, 0.0), [&side, &round(up)], sense).unwrap()
            };
            let [x, y, z] = near(sense);
            assert!(
                (y - up).abs() < 1e-9 && x.abs() < 1e-9 && z == 0.0,
                "{up}: {x} {y} {z}"
            );
            let [_, y, _] = near(!sense);
            assert!((y - (up - 2.0 * c)).abs() < 1e-9, "{up}: {y}");
        }
    }

    /// Two planes meet a third in one point. Asked for the sense in which they do not cross there,
    /// the meeting is none: the point was given as the bound, though it is not the one looked for.
    #[test]
    fn a_crossing_of_the_other_sense_only_is_no_meeting() {
        let k = Kernel::default();
        let plane = |normal: Vec3, at: f64| Implicit::Plane {
            origin: normal * at,
            normal,
        };
        let (a, b) = (plane(Vec3::X, 8.0), plane(Vec3::Y, 5.0));
        let found = |turn: Option<bool>| {
            let stays = [true, false];
            let sense = turn.map(|turn| Sense { turn, stays });
            let corner = Vec3::new(8.0, 0.0, 0.0);
            let section = Section::corner(corner, Vec3::ZERO, Vec3::Z).turning(sense);
            meet(&k, &a, &b, section, section, Ivl::from(0.0)).unwrap()
        };
        for turn in [None, Some(true)] {
            let distance = found(turn).unwrap().distance;
            assert!((distance.lo - 5.0).abs() < 1e-9 && (distance.hi - 5.0).abs() < 1e-9);
        }
        assert!(found(Some(false)).is_none());
    }

    fn plane_z() -> Implicit {
        Implicit::Plane {
            origin: Vec3::ZERO,
            normal: Vec3::Z,
        }
    }

    /// The same section turned about an axis 25 away: a torus of tube radius 9 beside the
    /// cylinder of radius 33, met in the plane through the axis.
    #[test]
    fn a_torus_is_crossed_where_its_section_is() {
        let c = 17f64.sqrt();
        let p = Vec3::new(33.0, 0.0, c);
        let side = Implicit::Cone {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            radius: 33.0,
            tan_angle: 0.0,
        };
        let ring = |z: f64| Implicit::Torus {
            centre: Vec3::new(0.0, 0.0, z),
            axis: Vec3::Z,
            major: 25.0,
            minor: 9.0,
        };
        let normal = Vec3::Y;
        let across = Implicit::Plane {
            origin: Vec3::ZERO,
            normal,
        };
        let turn = corner_turn(p, [Some(side), Some(ring(0.0)), Some(across)], 1e-3).unwrap();
        let sense = Sense {
            turn,
            stays: [true, false],
        };
        for up in [0.5, 1.1 * c, 2.0 * c, 5.0 * c] {
            let [x, y, z] = crossing_near(p, (normal, 0.0), [&side, &ring(up)], sense).unwrap();
            assert!(
                (z - up).abs() < 1e-8 && x.abs() < 1e-9 && y.abs() < 1e-9,
                "{up}: {x} {y} {z}"
            );
        }
    }

    /// A groove cut by a ball in the end of a pin, moved by twice the height of its rim over the
    /// ball's centre: the ball's other circle comes to lie on the old rim, so both surfaces hold
    /// the old corner, and which is nearer is rounding. The pin stays, so its line is followed,
    /// round the whole rim; the ball's leads to the far side of the pin.
    #[test]
    fn the_surface_that_stays_is_followed_where_both_hold_the_corner() {
        let c = 41f64.sqrt();
        let pin = Implicit::Cone {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            radius: 20.0,
            tan_angle: 0.0,
        };
        let ball = |up: f64| Implicit::Sphere {
            centre: Vec3::new(0.0, 0.0, up - c),
            radius: 21.0,
        };
        for i in 0..64 {
            let half = f64::from(i) * 0.1 - 3.15;
            let (sin, cos) = (
                2.0 * half / (1.0 + half * half),
                (1.0 - half * half) / (1.0 + half * half),
            );
            let p = Vec3::new(20.0 * cos, 20.0 * sin, 0.0);
            let normal = Vec3::new(-sin, cos, 0.0);
            let across = Implicit::Plane { origin: p, normal };
            let turn = corner_turn(p, [Some(pin), Some(ball(0.0)), Some(across)], 1e-3).unwrap();
            let up = 2.0 * c;
            for (pair, turn, stays) in [
                ([&pin, &ball(up)], turn, [true, false]),
                ([&ball(up), &pin], !turn, [false, true]),
            ] {
                let sense = Sense { turn, stays };
                let [x, y, z] = crossing_near(p, (normal, 0.0), pair, sense).unwrap();
                assert!(
                    (z - up).abs() < 1e-9 && x.abs() < 1e-9 && y.abs() < 1e-9,
                    "{i}: {x} {y} {z}"
                );
            }
        }
    }
}
